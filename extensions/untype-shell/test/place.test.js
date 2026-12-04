// place.test.js — GJS contract test for placement math (bottom + top anchor).

import System from 'system';

import {
    BOTTOM_MARGIN,
    TOP_MARGIN,
    chooseMonitorIndex,
    computePlacement,
    placementChanged,
    pointerOverFrame,
    shrinkWorkAreaForDock,
} from '../place.js';

let failures = 0;

function check(name, condition) {
    if (condition)
        print(`ok   ${name}`);
    else {
        failures++;
        print(`FAIL ${name}`);
    }
}

function eq(name, actual, expected) {
    check(`${name} (got ${JSON.stringify(actual)})`, actual === expected);
}

const WORK_AREA = {x: 0, y: 32, width: 1920, height: 1048};
const PILL = {width: 360, height: 72};

{
    const p = computePlacement(WORK_AREA, PILL);
    eq('bottom-anchored horizontally centred', p.x, (1920 - 360) / 2);
    eq('sits BOTTOM_MARGIN above work area bottom',
        p.y, WORK_AREA.y + WORK_AREA.height - PILL.height - BOTTOM_MARGIN);
    check('inside work area horizontally',
        p.x >= WORK_AREA.x && p.x + PILL.width <= WORK_AREA.x + WORK_AREA.width);
    check('inside work area vertically',
        p.y >= WORK_AREA.y && p.y + PILL.height <= WORK_AREA.y + WORK_AREA.height);
}

{
    const top = computePlacement(WORK_AREA, PILL, TOP_MARGIN, 'top');
    eq('top-anchored horizontally centred', top.x, (1920 - 360) / 2);
    eq('top-anchored sits TOP_MARGIN below work area top', top.y, WORK_AREA.y + TOP_MARGIN);
}

{
    const right = {x: 1920, y: 0, width: 2560, height: 1440};
    const p = computePlacement(right, PILL);
    check('follows monitor origin', p.x >= right.x);
    eq('centred on second monitor', p.x, right.x + (right.width - PILL.width) / 2);
    eq('bottom-anchored on second monitor',
        p.y, right.y + right.height - PILL.height - BOTTOM_MARGIN);
}

{
    const tiny = {x: 100, y: 50, width: 200, height: 100};
    const p = computePlacement(tiny, PILL);
    check('too-wide window clamped to origin', p.x >= tiny.x);
    check('too-tall window clamped to origin', p.y >= tiny.y);
}

{
    const base = computePlacement(WORK_AREA, PILL);
    const resized = computePlacement(WORK_AREA, {width: 420, height: 72});
    const moved = computePlacement({...WORK_AREA, height: 900}, PILL);
    check('window size change moves placement', base.x !== resized.x);
    check('work-area change moves placement', base.y !== moved.y);
    check('identical inputs are stable',
        placementChanged(base, computePlacement(WORK_AREA, PILL)) === false);
    check('changed placement reported as changed',
        placementChanged(base, resized) === true);
}

const BOTTOM_SIDE = 2;
const LEFT_SIDE = 3;

{
    const workArea = {x: 0, y: 0, width: 1920, height: 1032};
    const dock = {
        side: BOTTOM_SIDE, x: 480, y: 950, width: 960, height: 82,
        affectsStruts: false,
    };
    const shrunk = shrinkWorkAreaForDock(workArea, dock, BOTTOM_SIDE);
    check('bottom dock raises work area bottom', shrunk.height === 950 && shrunk.y === 0);
    check('width untouched', shrunk.width === 1920);

    const placed = computePlacement(shrunk, {width: 360, height: 76});
    check('pill sits above dock', placed.y === 950 - 76 - BOTTOM_MARGIN);

    const side = {side: LEFT_SIDE, x: 0, y: 100, width: 60, height: 832};
    check('side dock ignored', shrinkWorkAreaForDock(workArea, side, BOTTOM_SIDE).height === 1032);
    check('no dock unchanged', shrinkWorkAreaForDock(workArea, null, BOTTOM_SIDE).height === 1032);

    const fixed = {side: BOTTOM_SIDE, x: 0, y: 950, width: 1920, height: 82, affectsStruts: true};
    check('affectsStruts dock unchanged',
        shrinkWorkAreaForDock(workArea, fixed, BOTTOM_SIDE).height === 1032);
}

{
    eq('focused monitor wins',
        chooseMonitorIndex({focusMonitor: 1, pointerMonitor: 0, primaryIndex: 0, monitorCount: 2}), 1);
    eq('pointer fallback',
        chooseMonitorIndex({focusMonitor: -1, pointerMonitor: 1, primaryIndex: 0, monitorCount: 2}), 1);
    eq('primary last resort',
        chooseMonitorIndex({focusMonitor: -1, pointerMonitor: -1, primaryIndex: 0, monitorCount: 2}), 0);
    eq('out-of-range falls through',
        chooseMonitorIndex({focusMonitor: 2, pointerMonitor: 1, primaryIndex: 0, monitorCount: 2}), 1);
    eq('no monitor reports -1',
        chooseMonitorIndex({focusMonitor: -1, pointerMonitor: -1, primaryIndex: -1, monitorCount: 0}), -1);
}

{
    const frame = {x: 100, y: 200, width: 360, height: 56};
    check('pointer inside frame is hover', pointerOverFrame(frame, {x: 280, y: 228}));
    check('top-left inclusive', pointerOverFrame(frame, {x: 100, y: 200}));
    check('bottom-right exclusive', !pointerOverFrame(frame, {x: 460, y: 256}));
    check('no frame is never hover', !pointerOverFrame(null, {x: 0, y: 0}));
}

print(failures === 0 ? 'PASS place.test.js' : `FAIL place.test.js: ${failures} failure(s)`);
System.exit(failures === 0 ? 0 : 1);
