// resolve.js — PURE renderer-launch resolution for untype-hud
// (adapted from canonical/myna extensions/myna-shell/resolve.js).
//
// Resolution order:
//   1. `$UNTYPE_HUD_BINARY` — explicit developer override (fails cleanly if broken).
//   2. `$HOME/.local/bin/untype-hud` — user local install (`make install-local`).
//   3. `untype-hud` on PATH.
//   4. `/usr/bin/untype-hud` — system package install.

export const OVERRIDE_ENV = 'UNTYPE_HUD_BINARY';
export const BINARY_NAME = 'untype-hud';

/**
 * Resolve the argv that launches `untype-hud`.
 *
 * @param {object} deps
 * @param {function(string): (string|null)} deps.getenv
 * @param {function(string): boolean} deps.isExecutable
 * @returns {{argv: (string[]|null), source: string}}
 */
export function resolveHudLaunch({getenv, isExecutable}) {
    const override = getenv(OVERRIDE_ENV);
    if (override !== null && override !== undefined && override !== '') {
        return isExecutable(override)
            ? {argv: [override, '--host', 'gnome'], source: 'override'}
            : {argv: null, source: 'missing'};
    }

    const home = getenv('HOME');
    if (home) {
        const localBin = `${home}/.local/bin/${BINARY_NAME}`;
        if (isExecutable(localBin))
            return {argv: [localBin, '--host', 'gnome'], source: 'local-bin'};
    }

    if (isExecutable(BINARY_NAME))
        return {argv: [BINARY_NAME, '--host', 'gnome'], source: 'path'};

    const systemBin = `/usr/bin/${BINARY_NAME}`;
    if (isExecutable(systemBin))
        return {argv: [systemBin, '--host', 'gnome'], source: 'system-bin'};

    return {argv: null, source: 'missing'};
}
