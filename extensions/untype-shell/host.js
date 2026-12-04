// host.js — focus-safe overlay host for untype-hud
// (adapted from canonical/myna extensions/myna-shell/host.js with live
// OverlayPosition Top/Bottom tracking).

import Clutter from 'gi://Clutter';
import GObject from 'gi://GObject';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {
    BOTTOM_MARGIN,
    TOP_MARGIN,
    computePlacement,
    placementChanged,
    pointerOverFrame,
    shrinkWorkAreaForDock,
} from './place.js';
import {initialState, planRestart} from './respawn.js';
import {OVERRIDE_ENV, resolveHudLaunch} from './resolve.js';
import {DictationAnnouncer} from './announcer.js';
import {PillRegistration} from './registration.js';
import {configureTrustedWindow, getCursorTracker, launchTrustedClient} from './mutterCompat.js';

Gio._promisify(Gio.Subprocess.prototype, 'wait_async', 'wait_finish');

const HOVER_OPACITY = 51;
const HOVER_FADE_MS = 150;

function isExecutable(path) {
    if (path.includes('/'))
        return GLib.file_test(path, GLib.FileTest.IS_EXECUTABLE);
    return GLib.find_program_in_path(path) !== null;
}

export class OverlayHost {
    constructor({
        proxy,
        resolveTargetMonitor,
        getWorkAreaForMonitor,
        getDockReservedExtent = () => null,
        log = msg => console.log(`[untype-shell] ${msg}`),
    }) {
        this._resolveTargetMonitor = resolveTargetMonitor;
        this._getWorkAreaForMonitor = getWorkAreaForMonitor;
        this._getDockReservedExtent = getDockReservedExtent;
        this._log = log;
        this._proxy = proxy;
        this._registration = new PillRegistration({proxy, log});

        this._client = null;
        this._subprocess = null;
        this._window = null;
        this._monitorIndex = -1;
        this._restartState = initialState();
        this._dormant = false;
        this._anchor = 'bottom';

        this._windowSignals = null;
        this._spawnSignals = null;
        this._restartTimeoutId = 0;
        this._launchedAtMs = 0;
        this._announcer = null;

        this._cursorTracker = null;
        this._pointerPositionLaterId = 0;
        this._hovered = false;
        this._cancellable = null;
    }

    enable() {
        this._dormant = false;
        this._restartState = initialState();
        this._watchDaemon();
    }

    disable() {
        this._unwatchDaemon();
        this._registration.unregister();
        this._stopRenderer();
    }

    _watchDaemon() {
        this._proxy.whenReady(() => {
            this._proxy.proxy.connectObject(
                'notify::g-name-owner',
                () => this._onDaemonOwnerChanged(),
                'g-properties-changed',
                (_p, changed) => this._onDaemonPropertiesChanged(changed),
                this);
            this._syncOverlayAnchor();
            this._onDaemonOwnerChanged();
        });
    }

    _unwatchDaemon() {
        this._proxy.proxy?.disconnectObject(this);
    }

    _syncOverlayAnchor() {
        try {
            const v = this._proxy.proxy?.get_cached_property('OverlayPosition');
            const pos = v ? v.unpack() : 'bottom';
            this._anchor = pos === 'top' ? 'top' : 'bottom';
        } catch {
            this._anchor = 'bottom';
        }
    }

    _onDaemonPropertiesChanged(changedDict) {
        try {
            const v = changedDict.lookup_value('OverlayPosition', null);
            if (v) {
                const next = v.unpack() === 'top' ? 'top' : 'bottom';
                if (next !== this._anchor) {
                    this._anchor = next;
                    this._position();
                }
            }
        } catch {
            // Ignore malformed variant
        }
    }

    _onDaemonOwnerChanged() {
        if (this._proxy.present) {
            this._syncOverlayAnchor();
            this._onDaemonAppeared();
        } else {
            this._onDaemonVanished();
        }
    }

    _onDaemonAppeared() {
        if (this._subprocess || this._restartTimeoutId)
            return;
        this._dormant = false;
        this._restartState = initialState();
        this._log('daemon appeared; starting untype-hud');
        this._registration.register();
        this._spawn();
    }

    _onDaemonVanished() {
        this._registration.forget();
        if (!this._subprocess && !this._restartTimeoutId)
            return;
        this._log('daemon vanished; stopping untype-hud');
        this._stopRenderer();
    }

    _stopRenderer() {
        this._cancelPendingRestart();
        this._cancellable?.cancel();
        this._cancellable = null;

        this._stopHoverWatch();
        this._raiseAboveOverview(false);

        try {
            this._subprocess?.force_exit();
        } catch (e) {
            logError(e, '[untype-shell] error terminating untype-hud');
        }

        global.window_manager.disconnectObject(this);
        Main.overview.disconnectObject(this);
        global.display.disconnectObject(this);
        global.backend.get_monitor_manager().disconnectObject(this);
        this._disconnectWindowSignals();
        this._disconnectSpawnSignals();

        this._subprocess = null;
        this._client = null;
        this._window = null;
        this._announcer?.disable();
        this._announcer = null;
    }

    _giveUp() {
        this._dormant = true;
        this._registration.unregister();
    }

    get dormant() {
        return this._dormant;
    }

    positionNow() {
        this._position();
    }

    _spawn() {
        const launch = resolveHudLaunch({getenv: GLib.getenv, isExecutable});
        if (launch.argv === null) {
            this._log(
                `untype-hud not found (${launch.source}); staying dormant — ` +
                `install untype-hud or set ${OVERRIDE_ENV}`);
            this._giveUp();
            return;
        }

        let client, subprocess;
        try {
            const launcher = new Gio.SubprocessLauncher({
                flags: Gio.SubprocessFlags.NONE,
            });
            ({client, subprocess} = launchTrustedClient({
                WaylandClient: Meta.WaylandClient,
                context: global.context,
                display: global.display,
                launcher,
                argv: launch.argv,
            }));
        } catch (e) {
            logError(e, `[untype-shell] failed to launch renderer (${launch.source})`);
            this._scheduleRestart(false, 0);
            return;
        }

        if (!subprocess) {
            this._log(`failed to launch renderer (${launch.source}); staying dormant`);
            this._giveUp();
            return;
        }

        this._client = client;
        this._launchedAtMs = GLib.get_monotonic_time() / 1000;
        this._log(`launched untype-hud via ${launch.source}: ${launch.argv.join(' ')}`);

        global.window_manager.connectObject(
            'map',
            (_wm, actor) => this._onWindowMapped(actor.get_meta_window()),
            GObject.ConnectFlags.AFTER,
            this);

        this._spawnSignals = {};
        global.display.connectObject(
            'window-created',
            (_display, window) => this._onWindowCreated(window),
            this._spawnSignals);

        const cancellable = new Gio.Cancellable();
        this._cancellable = cancellable;
        this._subprocess = subprocess;
        this._watchExit(this._subprocess, cancellable);
    }

    async _watchExit(subprocess, cancellable) {
        if (!subprocess)
            return;
        try {
            await subprocess.wait_async(cancellable);
        } catch (e) {
            if (!e.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.CANCELLED))
                logError(e, '[untype-shell] error awaiting renderer exit');
            return;
        }
        if (!cancellable.is_cancelled())
            this._onRendererExited();
    }

    _ownsWindow(window) {
        return this._client?.owns_window(window) ?? false;
    }

    _onWindowCreated(window) {
        if (this._window || !this._ownsWindow(window))
            return;
        try {
            configureTrustedWindow({
                client: this._client,
                window,
                dockType: Meta.WindowType.DOCK,
            });
        } catch (e) {
            logError(e, '[untype-shell] error dock-typing overlay window at creation');
        }
    }

    _onWindowMapped(window) {
        if (window === this._window) {
            this._makeOverlay(window);
            this._position();
            return;
        }
        if (this._window || !this._ownsWindow(window))
            return;

        this._adopt(window);
    }

    _adopt(window) {
        this._window = window;
        this._monitorIndex = this._resolveTargetMonitor();
        this._log(`adopted overlay window (monitor ${this._monitorIndex})`);

        if (!this._announcer) {
            this._announcer = new DictationAnnouncer({
                proxy: this._proxy,
                log: this._log,
            });
            this._announcer.enable();
        }
        this._makeOverlay(window);
        this._connectOverview();
        this._startHoverWatch();

        this._windowSignals = {};
        window.connectObject(
            'unmanaged', () => this._onWindowUnmanaged(window),
            'size-changed', () => this._position(),
            'position-changed', () => this._position(),
            this._windowSignals);

        global.display.connectObject(
            'workareas-changed', () => this._position(), this);
        const monitorManager = global.backend.get_monitor_manager?.();
        monitorManager?.connectObject(
            'monitors-changed', () => this._onMonitorsChanged(), this);

        this._position();
    }

    _onWindowUnmanaged(window) {
        if (window !== this._window)
            return;
        this._disconnectOverview();
        this._stopHoverWatch();
        this._disconnectWindowSignals();
        global.display.disconnectObject(this);
        global.backend.get_monitor_manager().disconnectObject(this);
        this._window = null;
        this._monitorIndex = -1;
        this._announcer?.disable();
        this._announcer = null;
    }

    _disconnectWindowSignals() {
        if (this._windowSignals) {
            this._window?.disconnectObject(this._windowSignals);
            this._windowSignals = null;
        }
    }

    _disconnectSpawnSignals() {
        if (this._spawnSignals) {
            global.display.disconnectObject(this._spawnSignals);
            this._spawnSignals = null;
        }
    }

    _makeOverlay(window) {
        try {
            configureTrustedWindow({
                client: this._client,
                window,
                dockType: Meta.WindowType.DOCK,
            });
            window.stick();
            window.make_above();
        } catch (e) {
            logError(e, '[untype-shell] error configuring overlay window');
        }
    }

    _connectOverview() {
        Main.overview.connectObject(
            'showing', () => this._raiseAboveOverview(true),
            'hidden', () => this._raiseAboveOverview(false),
            this);
        if (Main.overview.visible)
            this._raiseAboveOverview(true);
    }

    _raiseAboveOverview(above) {
        const actor = this._window?.get_compositor_private();
        if (!actor)
            return;
        try {
            const parent = actor.get_parent();
            const target = above ? Main.layoutManager.uiGroup : global.window_group;
            if (parent === target)
                return;
            parent?.remove_child(actor);
            target.add_child(actor);
            if (above)
                Main.layoutManager.uiGroup.set_child_above_sibling(actor, null);
        } catch (e) {
            logError(e, '[untype-shell] error raising overlay over overview');
        }
    }

    _disconnectOverview() {
        Main.overview.disconnectObject(this);
    }

    _startHoverWatch() {
        this._stopHoverWatch();
        this._cursorTracker = getCursorTracker({
            backend: global.backend,
            display: global.display,
            CursorTracker: Meta.CursorTracker,
        });
        this._cursorTracker.connectObject(
            'position-invalidated',
            () => this._queuePointerPositionUpdate(),
            this);
        this._updatePointerPosition();
    }

    _stopHoverWatch() {
        this._cursorTracker?.disconnectObject(this);
        if (this._pointerPositionLaterId) {
            global.compositor.get_laters().remove(this._pointerPositionLaterId);
            this._pointerPositionLaterId = 0;
        }
        this._cursorTracker = null;
        this._hovered = false;
    }

    _queuePointerPositionUpdate() {
        if (this._pointerPositionLaterId)
            return;
        this._pointerPositionLaterId = global.compositor.get_laters().add(
            Meta.LaterType.BEFORE_REDRAW, () => {
                this._pointerPositionLaterId = 0;
                this._updatePointerPosition();
                return GLib.SOURCE_REMOVE;
            });
    }

    _updatePointerPosition() {
        const [coords] = this._cursorTracker.get_pointer();
        this._onPointerMoved(coords.x, coords.y);
    }

    _onPointerMoved(x, y) {
        if (!this._window)
            return;
        const over = pointerOverFrame(this._window.get_frame_rect(), {x, y});
        if (over === this._hovered)
            return;
        this._hovered = over;
        const actor = this._window.get_compositor_private();
        if (!actor)
            return;
        actor.ease({
            opacity: over ? HOVER_OPACITY : 255,
            duration: HOVER_FADE_MS,
            mode: Clutter.AnimationMode.EASE_OUT_QUAD,
        });
    }

    _onMonitorsChanged() {
        this._monitorIndex = this._resolveTargetMonitor();
        this._position();
    }

    _position() {
        if (!this._window || this._positioning)
            return;
        if (this._monitorIndex < 0)
            this._monitorIndex = this._resolveTargetMonitor();
        if (this._monitorIndex < 0)
            return;

        let workArea = this._getWorkAreaForMonitor(this._monitorIndex);
        if (!workArea)
            return;

        if (this._anchor === 'bottom') {
            workArea = shrinkWorkAreaForDock(
                workArea,
                this._getDockReservedExtent(this._monitorIndex),
                St.Side.BOTTOM);
        }

        const frame = this._window.get_frame_rect();
        const margin = this._anchor === 'top' ? TOP_MARGIN : BOTTOM_MARGIN;
        const target = computePlacement(
            workArea,
            {width: frame.width, height: frame.height},
            margin,
            this._anchor);
        const current = {x: frame.x, y: frame.y};
        if (!placementChanged(current, target))
            return;

        this._positioning = true;
        try {
            this._window.move_frame(false, target.x, target.y);
        } catch (e) {
            logError(e, '[untype-shell] error positioning overlay window');
        } finally {
            this._positioning = false;
        }
    }

    _onRendererExited() {
        const uptimeMs = GLib.get_monotonic_time() / 1000 - this._launchedAtMs;
        this._disconnectOverview();
        this._stopHoverWatch();
        this._disconnectWindowSignals();
        this._disconnectSpawnSignals();
        global.display.disconnectObject(this);
        global.backend.get_monitor_manager().disconnectObject(this);
        global.window_manager.disconnectObject(this);
        this._window = null;
        this._monitorIndex = -1;
        this._client = null;
        this._subprocess = null;
        this._announcer?.disable();
        this._announcer = null;
        this._scheduleRestart(false, uptimeMs);
    }

    _scheduleRestart(expected, uptimeMs) {
        const plan = planRestart(this._restartState, {expected, uptimeMs});
        this._restartState = {consecutiveFailures: plan.consecutiveFailures};

        if (plan.dormant) {
            this._giveUp();
            this._log(
                `untype-hud failed ${plan.consecutiveFailures} times; ` +
                'going dormant until next enable');
            return;
        }
        if (!plan.restart)
            return;

        this._cancelPendingRestart();
        this._restartTimeoutId = GLib.timeout_add(
            GLib.PRIORITY_DEFAULT, plan.delayMs, () => {
                this._restartTimeoutId = 0;
                if (this._proxy.present)
                    this._spawn();
                return GLib.SOURCE_REMOVE;
            });
    }

    _cancelPendingRestart() {
        if (this._restartTimeoutId) {
            GLib.source_remove(this._restartTimeoutId);
            this._restartTimeoutId = 0;
        }
    }
}
