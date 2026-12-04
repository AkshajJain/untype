// dictationProxy.js — shared well-known-name proxy for dev.untype.Dictation
// (adapted verbatim from canonical/myna extensions/myna-shell/dictationProxy.js).

import Gio from 'gi://Gio';

const BUS_NAME = 'dev.untype.Dictation';
const OBJECT_PATH = '/dev/untype/Dictation';
const IFACE = 'dev.untype.Dictation';

export class DictationProxy {
    constructor({log = () => {}} = {}) {
        this._log = log;
        this._proxy = null;
        this._cancellable = null;
        this._readyCallbacks = [];
    }

    start() {
        if (this._proxy)
            return;

        this._cancellable?.cancel();
        const cancellable = new Gio.Cancellable();
        this._cancellable = cancellable;
        Gio.DBusProxy.new_for_bus(
            Gio.BusType.SESSION,
            Gio.DBusProxyFlags.DO_NOT_CONNECT_SIGNALS |
            Gio.DBusProxyFlags.DO_NOT_AUTO_START,
            null,
            BUS_NAME,
            OBJECT_PATH,
            IFACE,
            cancellable,
            (source, res) => {
                try {
                    this._proxy = Gio.DBusProxy.new_for_bus_finish(res);
                } catch (e) {
                    if (!e.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.CANCELLED))
                        this._log(`dictation proxy unavailable: ${e.message ?? e}`);
                    return;
                }
                const pending = this._readyCallbacks;
                this._readyCallbacks = [];
                for (const callback of pending)
                    callback();
            }
        );
    }

    stop() {
        this._cancellable?.cancel();
        this._cancellable = null;
        this._readyCallbacks = [];
        this._proxy?.disconnectObject(this);
        this._proxy = null;
    }

    whenReady(callback) {
        if (this._proxy)
            callback();
        else
            this._readyCallbacks.push(callback);
    }

    get proxy() {
        return this._proxy;
    }

    get present() {
        return (this._proxy?.get_name_owner() ?? null) !== null;
    }
}
