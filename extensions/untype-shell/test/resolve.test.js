// resolve.test.js — GJS contract test for untype-hud launch resolution.

import System from 'system';

import {BINARY_NAME, OVERRIDE_ENV, resolveHudLaunch} from '../resolve.js';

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

function deepEq(name, actual, expected) {
    check(`${name} (got ${JSON.stringify(actual)})`, JSON.stringify(actual) === JSON.stringify(expected));
}

function fakes({env = {}, executable = []} = {}) {
    return {
        getenv: name => env[name] ?? null,
        isExecutable: path => executable.includes(path),
    };
}

{
    const local = resolveHudLaunch(fakes({
        env: {HOME: '/home/alice'},
        executable: ['/home/alice/.local/bin/untype-hud', '/usr/bin/untype-hud'],
    }));
    deepEq('prefers ~/.local/bin/untype-hud', local.argv, ['/home/alice/.local/bin/untype-hud', '--host', 'gnome']);
    eq('source is local-bin', local.source, 'local-bin');
}

{
    const onPath = resolveHudLaunch(fakes({
        env: {HOME: '/home/alice'},
        executable: [BINARY_NAME],
    }));
    deepEq('falls back to PATH binary', onPath.argv, [BINARY_NAME, '--host', 'gnome']);
    eq('source is path', onPath.source, 'path');
}

{
    const sys = resolveHudLaunch(fakes({
        executable: ['/usr/bin/untype-hud'],
    }));
    deepEq('falls back to /usr/bin/untype-hud', sys.argv, ['/usr/bin/untype-hud', '--host', 'gnome']);
    eq('source is system-bin', sys.source, 'system-bin');
}

{
    const override = resolveHudLaunch(fakes({
        env: {[OVERRIDE_ENV]: '/dev/target/debug/untype-hud', HOME: '/home/alice'},
        executable: ['/dev/target/debug/untype-hud', '/home/alice/.local/bin/untype-hud'],
    }));
    deepEq('override outranks local-bin', override.argv, ['/dev/target/debug/untype-hud', '--host', 'gnome']);
    eq('source is override', override.source, 'override');
}

{
    const broken = resolveHudLaunch(fakes({
        env: {[OVERRIDE_ENV]: '/nope/untype-hud'},
        executable: ['/usr/bin/untype-hud'],
    }));
    eq('broken override does not silently fall back', broken.argv, null);
    eq('broken override reported missing', broken.source, 'missing');

    const nothing = resolveHudLaunch(fakes({}));
    eq('nothing installed → null argv', nothing.argv, null);
    eq('nothing installed → missing', nothing.source, 'missing');
}

print(failures === 0 ? 'PASS resolve.test.js' : `FAIL resolve.test.js: ${failures} failure(s)`);
System.exit(failures === 0 ? 0 : 1);
