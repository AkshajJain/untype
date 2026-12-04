// extension.js — GNOME Shell entry point for Untype's focus-safe overlay host
// (adapted verbatim from canonical/myna extensions/myna-shell/extension.js).

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import Meta from 'gi://Meta';

import {DictationProxy} from './dictationProxy.js';
import {watchDashToDockStruts} from './dockStrutsConsumer.js';
import {OverlayHost} from './host.js';
import {chooseMonitorIndex} from './place.js';

export default class UntypeShellExtension extends Extension {
    enable() {
        const isWayland = Meta.is_wayland_compositor?.() ?? true;
        if (!isWayland)
            return;

        // Shared proxy for dev.untype.Dictation (keeps adding a native GNOME
        // top-bar indicator trivial later without a second bus watch).
        this._proxy = new DictationProxy({
            log: msg => console.log(`[untype-shell] ${msg}`),
        });
        this._proxy.start();

        this._host = new OverlayHost({
            proxy: this._proxy,
            resolveTargetMonitor: () => chooseMonitorIndex({
                focusMonitor: global.display.focus_window?.get_monitor() ?? -1,
                pointerMonitor: global.display.get_current_monitor?.() ?? -1,
                primaryIndex: Main.layoutManager.primaryIndex,
                monitorCount: Main.layoutManager.monitors.length,
            }),
            getWorkAreaForMonitor: index => {
                if (index < 0)
                    return null;
                const rect = Main.layoutManager.getWorkAreaForMonitor(index);
                return {
                    x: rect.x,
                    y: rect.y,
                    width: rect.width,
                    height: rect.height,
                };
            },
            getDockReservedExtent: index =>
                this._dockMonitors?.[index] ?? null,
        });

        if (Main.layoutManager._startingUp) {
            Main.layoutManager.connectObject('startup-complete',
                () => this._host.enable(), this);
        } else {
            this._host.enable();
        }

        this._dockWatch = watchDashToDockStruts(this, monitors => {
            this._dockMonitors = monitors;
            this._host.positionNow();
        });
    }

    disable() {
        if (!this._host)
            return;
        Main.layoutManager.disconnectObject(this);
        this._dockWatch?.disconnect();
        this._dockWatch = null;
        this._dockMonitors = null;
        this._host.disable();
        this._host = null;
        this._proxy?.stop();
        this._proxy = null;
    }
}
