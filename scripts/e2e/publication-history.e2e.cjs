// Exercise the checker as a CLI against real synthetic Git DAGs. Only the three
// audited lib.rs blob IDs are substituted, so a shallow checkout needs no private files.
const test = require('node:test');
const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

test('strict publication proves the paired removal before accepting an identical-tree PR merge', t => {
  const cwd = fs.mkdtempSync(path.join(os.tmpdir(), 'td-merge-'));
  t.after(() => fs.rmSync(cwd, { recursive: true, force: true }));
  const git = (...args) => {
    const result = spawnSync('git', ['-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid', ...args], { cwd, encoding: 'utf8' });
    assert.equal(result.status, 0, result.stderr);
    return result.stdout.trim();
  };
  git('init', '-q');
  const dir = path.join(cwd, 'app/src-tauri/src');
  fs.mkdirSync(dir, { recursive: true });
  const lib = path.join(dir, 'lib.rs');
  const cache = path.join(dir, 'jni_cache.rs');
  const tree = () => { git('add', '-A', '--', 'app'); return git('write-tree'); };
  const commit = (root, ...parents) => git('commit-tree', root, ...parents.flatMap(id => ['-p', id]), '-m', 'fixture');
  const blob = () => git('hash-object', lib);
  fs.writeFileSync(lib, 'mod original;\n');
  fs.writeFileSync(cache, 'fixture\n');
  const before = blob();
  const base = commit(tree());
  fs.writeFileSync(lib, 'mod intermediate;\n');
  const middle = blob();
  const prior = commit(tree(), base);
  fs.writeFileSync(lib, '#[cfg(target_os = "android")]\nmod intermediate;\n');
  const after = blob();
  const retained = tree();
  fs.unlinkSync(cache);
  const clean = tree();
  const removed = commit(clean, prior);
  const merge = commit(clean, base, removed);
  git('update-ref', 'refs/remotes/fixture/main', base);
  const checker = path.join(cwd, 'checker.cjs');
  const source = fs.readFileSync(path.resolve(__dirname, '../check-android-publication.cjs'), 'utf8');
  fs.writeFileSync(checker, source
    .replaceAll('a4ccd92b00ab48e29e21d594ec1d16ddd05b5f2f', before)
    .replaceAll('7222fabe67a18d0cbf0afce1b650d348c27a076f', middle)
    .replaceAll('d4a7146cbf0e57ab824ca83353670b88c6be8196', after));
  const check = (expected, args, input = '') => {
    const result = spawnSync(process.execPath, [checker, '--repo', cwd, '--strict', ...args], { cwd, input, encoding: 'utf8' });
    assert.equal(result.status, expected, result.stderr + result.stdout);
  };
  const range = (tip, status, from = base) => check(status, ['--range', from + '..' + tip]);
  range(removed, 0);
  range(merge, 0);
  const squash = commit(clean, base);
  range(squash, 1);
  for (const previous of ['0'.repeat(40), base]) {
    for (const [tip, status] of [[merge, 0], [squash, 1]]) {
      check(status, ['--pre-push', 'fixture'], 'refs/heads/check ' + tip + ' refs/heads/check ' + previous + '\n');
    }
  }
  range(commit(clean, base, prior, removed), 1);
  range(commit(clean, base, squash), 1);
  range(commit(clean, base, commit(clean, prior, removed)), 1, removed);
  const noDeletion = commit(retained, prior);
  range(commit(clean, base, noDeletion), 1);
  const changed = commit(clean, base, prior);
  range(changed, 1);
  git('update-ref', 'HEAD', base);
  check(1, ['--staged']);
  fs.appendFileSync(lib, 'mod extra;\n');
  range(commit(tree(), base, removed), 1);
  fs.writeFileSync(lib, '#[cfg(target_os = "android")]\nmod intermediate;\n');
  fs.writeFileSync(path.join(dir, 'Other.java'), 'fixture');
  const privateAddition = commit(tree(), removed);
  const reverted = commit(clean, privateAddition);
  range(commit(clean, base, reverted), 1);
  // A deletion against another parent cannot prove the edge that adds the guard.
  fs.unlinkSync(path.join(dir, 'Other.java'));
  fs.writeFileSync(lib, 'mod intermediate;\n');
  const alreadyDeleted = commit(tree(), prior);
  range(commit(clean, alreadyDeleted, base), 1);
});

test('a two-parent merge may carry Android-guarded lines from an inspected parent but not add its own', t => {
  const cwd = fs.mkdtempSync(path.join(os.tmpdir(), 'td-inherit-'));
  t.after(() => fs.rmSync(cwd, { recursive: true, force: true }));
  const git = (...args) => {
    const result = spawnSync('git', ['-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid', ...args], { cwd, encoding: 'utf8' });
    assert.equal(result.status, 0, result.stderr);
    return result.stdout.trim();
  };
  git('init', '-q');
  const dir = path.join(cwd, 'app/src-tauri/src');
  fs.mkdirSync(dir, { recursive: true });
  const shared = path.join(dir, 'shared.rs');
  const guarded = '#[cfg(target_os = "android")]\nfn mobile() {}\n';
  const plain = Array.from({ length: 20 }, (_, i) => `fn desktop_${i}() {}\n`).join('');
  const tree = () => { git('add', '-A', '--', 'app'); return git('write-tree'); };
  const commit = (root, ...parents) => git('commit-tree', root, ...parents.flatMap(id => ['-p', id]), '-m', 'fixture');
  fs.writeFileSync(shared, guarded + plain);
  const base = commit(tree());
  // The published side moved the guarded block. That history is already public.
  fs.writeFileSync(shared, plain + guarded);
  const published = commit(tree(), base);
  // The incoming side keeps the block where it was and changes another file.
  fs.writeFileSync(path.join(dir, 'other.rs'), 'fn incoming() {}\n');
  fs.writeFileSync(shared, guarded + plain);
  const incoming = commit(tree(), base);
  const check = (expected, from, tip) => {
    const result = spawnSync(process.execPath, [path.resolve(__dirname, '../check-android-publication.cjs'), '--repo', cwd, '--strict', '--range', from + '..' + tip], { cwd, encoding: 'utf8' });
    assert.equal(result.status, expected, result.stderr + result.stdout);
    return result;
  };
  // Against the published parent the merge shows the guard as added, but it
  // only brings in the incoming parent's file, whose own edge was inspected.
  const merge = commit(tree(), published, incoming);
  check(0, published, merge);
  // The same lines are refused when the parent that holds them was not inspected.
  check(1, incoming, commit(tree(), incoming, published));
  // A merge that also adds a line of its own to that file proves nothing.
  fs.writeFileSync(shared, guarded + plain + 'fn resolution() {}\n');
  const changed = check(1, published, commit(tree(), published, incoming));
  assert.match(changed.stderr, /shared\.rs: added Android implementation/);
  // A guard added against both parents is refused as before.
  fs.writeFileSync(shared, guarded + guarded + plain);
  check(1, published, commit(tree(), published, incoming));
});
