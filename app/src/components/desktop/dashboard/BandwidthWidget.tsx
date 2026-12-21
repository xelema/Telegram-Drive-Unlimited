import { useId } from 'react';
import { useTranslation } from 'react-i18next';
import { BandwidthStats } from '../../../types';
import { formatBytes } from '../../../utils';

interface BandwidthWidgetProps {
    bandwidth: BandwidthStats | null;
    onOpen?: () => void;
}

// The weekly quota is counted but never enforced in this build, so the widget
// shows usage and the weekly reset without a cap, a progress bar or a remainder.
export function BandwidthWidget({ bandwidth, onOpen }: BandwidthWidgetProps) {
    const { t, i18n } = useTranslation();
    const description = useId();
    if (!bandwidth) return onOpen ? (
        <button type="button" onClick={onOpen} className="mt-1.5 w-full text-start text-metadata text-app-warning"
            aria-label={t('settings.weekly_quota') + ' · ' + t('transferLimits.accounting')}>
            {t('transferLimits.accounting')}
        </button>
    ) : null;
    const total = bandwidth.up_bytes + bandwidth.down_bytes;
    const held = bandwidth.reserved_bytes ?? 0;
    const monday = new Date(bandwidth.date + 'T00:00:00');
    monday.setDate(monday.getDate() + 7);
    const content = <span id={description} className="block space-y-1">
        <span className="flex justify-between gap-1">
            <span>{t('transferLimits.used')}</span>
            <bdi>{formatBytes(Math.max(0, total - held))}</bdi>
        </span>
        {held > 0 && <span className="flex justify-between">{t('transferLimits.reserved')}<bdi>{formatBytes(held)}</bdi></span>}
        {Number.isFinite(+monday) && <span className="flex flex-wrap justify-end gap-1 text-badge">
            <span>{t('transferLimits.reset', {date: monday.toLocaleDateString(i18n.language, { month: 'short', day: 'numeric' })})}</span>
        </span>}
    </span>;
    const style = 'mt-1.5 block w-full space-y-1 text-start text-metadata text-app-text-secondary';
    return onOpen
        ? <button type="button" className={style} onClick={onOpen} aria-describedby={description} aria-label={t('settings.weekly_quota')}>{content}</button>
        : <div className={style}>{content}</div>;
}
