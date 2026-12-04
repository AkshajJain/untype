// host.test.js — headless logic test for untype-shell OverlayHost.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import System from 'system';

import {computePlacement, placementChanged} from '../place.js';
import {initialState, planRestart} from '../respawn.js';
import {BINARY_NAME, resolveHudLaunch} from '../resolve.js';

let failures = 0;
function check(name, cond) {
    if (cond)
        print(`ok   ${name}`);
    else {
        failures++;
        print(`FAIL ${name}`);
    }
}
function eq(name, a, b) {
    check(`${name} (got ${JSON.stringify(a)})`, JSON.stringify(a) === JSON.stringify(b));
}

{
    const launch = resolveHudLaunch({
        getenv: () => null,
        isExecutable: p => p === BINARY_NAME,
    });
    eq('launches untype-hud with gnome host mode', launch.argv, [BINARY_NAME, '--host', 'gnome']);
}

{
    const workArea = {x: 0, y: 0, width: 1920, height: 1032};
    const target = computePlacement(workArea, {width: 360, height: 76});
    eq('pill horizontally centred', target.x, Math.round((1920 - 360) / 2));
    check('pill sits above work-area bottom', target.y === 1032 - 76 - 24);
    check('unchanged placement is no-op', !placementChanged(target, {x: target.x, y: target.y}));
    check('changed placement detected', placementChanged(target, {x: target.x + 5, y: target.y}));
}

{
    let state = initialState();
    let plan = planRestart(state, {expected: false, uptimeMs: 120000});
    check('crash after healthy run restarts', plan.restart);
    eq('at base backoff', plan.delayMs, 500);

    plan = planRestart(state, {expected: true, uptimeMs: 5000});
    check('expected exit never restarts', !plan.restart);

    state = initialState();
    let dormant = false;
    for (let i = 0; i < 10; i++) {
        plan = planRestart(state, {expected: false, uptimeMs: 10});
        state = {consecutiveFailures: plan.consecutiveFailures};
        if (plan.dormant) {
            dormant = true;
            break;
        }
    }
    check('crash loop goes dormant', dormant);
}

Gio._promisify(Gio.Subprocess.prototype, 'wait_async', 'wait_finish');

async function watchExit(subprocess, cancellable) {
    try {
        await subprocess.wait_async(cancellable);
    } catch (e) {
        if (!e.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.CANCELLED))
            throw e;
        return false;
    }
    return !cancellable.is_cancelled();
}

const loop = new GLib.MainLoop(null, false);
(async () => {
    const proc = Gio.Subprocess.new(['sh', '-c', 'exit 0'], Gio.SubprocessFlags.NONE);
    check('normal renderer exit drives respawn', await watchExit(proc, new Gio.Cancellable()));

    const sleeper = Gio.Subprocess.new(['sleep', '30'], Gio.SubprocessFlags.NONE);
    const cancellable = new Gio.Cancellable();
    const pending = watchExit(sleeper, cancellable);
    cancellable.cancel();
    check('cancelled wait does NOT respawn', !(await pending));
    sleeper.force_exit();

    print(failures === 0 ? 'PASS host.test.js' : `FAIL host.test.js: ${failures} failure(s)`);
    loop.quit();
    System.exit(failures === 0 ? 0 : 1);
})();
loop.run();
