// place.js — PURE placement math for the hosted overlay window
// (adapted from canonical/myna extensions/myna-shell/place.js with Top/Bottom anchor support).

export const BOTTOM_MARGIN = 24;
export const TOP_MARGIN = 24;

/**
 * Where to put the hosted window: horizontally centred on the work area,
 * sitting `margin` from the bottom or top edge depending on `anchor`.
 *
 * @param {{x: number, y: number, width: number, height: number}} workArea
 * @param {{width: number, height: number}} windowSize
 * @param {number} [margin]
 * @param {'bottom'|'top'} [anchor]
 * @returns {{x: number, y: number}}
 */
export function computePlacement(
    workArea,
    windowSize,
    margin = BOTTOM_MARGIN,
    anchor = 'bottom'
) {
    const centredX = workArea.x + Math.round((workArea.width - windowSize.width) / 2);
    const maxY = Math.max(workArea.y, workArea.y + workArea.height - windowSize.height);
    const targetY = anchor === 'top'
        ? Math.min(maxY, workArea.y + margin)
        : Math.max(workArea.y, workArea.y + workArea.height - windowSize.height - margin);
    return {
        x: Math.max(workArea.x, centredX),
        y: targetY,
    };
}

export function placementChanged(current, target) {
    return current.x !== target.x || current.y !== target.y;
}

export function shrinkWorkAreaForDock(workArea, dockExtent, bottomSide) {
    if (!dockExtent || dockExtent.side !== bottomSide || dockExtent.affectsStruts)
        return workArea;

    const reservedTop = dockExtent.y;
    const workAreaBottom = workArea.y + workArea.height;
    if (reservedTop >= workAreaBottom)
        return workArea;

    return {
        x: workArea.x,
        y: workArea.y,
        width: workArea.width,
        height: Math.max(0, reservedTop - workArea.y),
    };
}

export function chooseMonitorIndex({
    focusMonitor = -1,
    pointerMonitor = -1,
    primaryIndex = -1,
    monitorCount = 0,
}) {
    const usable = index =>
        Number.isInteger(index) && index >= 0 && index < monitorCount;

    for (const candidate of [focusMonitor, pointerMonitor, primaryIndex]) {
        if (usable(candidate))
            return candidate;
    }
    return -1;
}

export function pointerOverFrame(frame, pointer) {
    if (!frame || !pointer)
        return false;
    return pointer.x >= frame.x && pointer.x < frame.x + frame.width &&
        pointer.y >= frame.y && pointer.y < frame.y + frame.height;
}
