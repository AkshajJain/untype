// registration.test.js — PillRegistration against a private session D-Bus
// implementing dev.untype.Dictation.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import System from 'system';

import {DictationProxy} from '../dictationProxy.js';
import {PillRegistration} from '../registration.js';

let failures = 0;
function check(name, cond) {
    if (cond)
        print(`ok   ${name}`);
    else {
        failures++;
        print(`FAIL ${name}`);
    }
}

const NAME = 'dev.untype.Dictation';
const PATH = '/dev/untype/Dictation';
const XML = `<node><interface name='${NAME}'>
  <method name='RegisterClient'/>
  <method name='UnregisterClient'/>
  <property name='State' type='s' access='read'/>
</interface></node>`;

if (!GLib.getenv('DBUS_SESSION_BUS_ADDRESS')) {
    print('skip no session bus (run under dbus-run-session)');
    System.exit(0);
}

const calls = [];
const bus = Gio.DBusConnection.new_for_address_sync(
    Gio.dbus_address_get_for_bus_sync(Gio.BusType.SESSION, null),
    Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT |
    Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION, null, null);
const info = Gio.DBusNodeInfo.new_for_xml(XML).lookup_interface(NAME);
bus.register_object(PATH, info, (conn, sender, path, iface, method, params, invocation) => {
    calls.push(`${method} ${sender}`);
    invocation.return_value(null);
}, () => new GLib.Variant('s', 'idle'), null);

const loop = new GLib.MainLoop(null, false);
function until(what, done) {
    return new Promise(resolve => {
        const deadline = GLib.get_monotonic_time() + 5e6;
        GLib.timeout_add(GLib.PRIORITY_DEFAULT, 10, () => {
            if (done()) {
                resolve();
                return GLib.SOURCE_REMOVE;
            }
            if (GLib.get_monotonic_time() > deadline) {
                check(`timed out waiting for ${what}`, false);
                resolve();
                return GLib.SOURCE_REMOVE;
            }
            return GLib.SOURCE_CONTINUE;
        });
    });
}

(async () => {
    try {
        bus.call_sync('org.freedesktop.DBus', '/org/freedesktop/DBus',
            'org.freedesktop.DBus', 'RequestName',
            new GLib.Variant('(su)', [NAME, 0]), null, Gio.DBusCallFlags.NONE, -1, null);

        const proxy = new DictationProxy();
        proxy.start();
        await until('the proxy', () => proxy.proxy !== null);
        const registration = new PillRegistration({proxy, log: m => print(`# ${m}`)});

        check('nothing is registered at first', !registration.registered);
        registration.unregister();
        check('withdrawing unregistered says nothing', calls.length === 0);

        registration.register();
        registration.register();
        check('register is idempotent', registration.registered);
        await until('RegisterClient', () => calls.length >= 1);
        check('daemon saw one RegisterClient', calls.length === 1 &&
            calls[0].startsWith('RegisterClient :1.'));

        registration.unregister();
        check('unregister clears state', !registration.registered);
        await until('UnregisterClient', () => calls.length >= 2);
        check('daemon saw UnregisterClient from same sender',
            calls[1] === calls[0].replace('RegisterClient', 'UnregisterClient'));

        registration.register();
        await until('second RegisterClient', () => calls.length >= 3);
        registration.forget();
        check('forget clears state', !registration.registered);
        registration.unregister();
        await new Promise(resolve => GLib.timeout_add(GLib.PRIORITY_DEFAULT, 150, () => {
            resolve();
            return GLib.SOURCE_REMOVE;
        }));
        check('forgetting sends nothing', calls.length === 3);

        loop.quit();
        System.exit(failures === 0 ? 0 : 1);
    } catch (e) {
        print(`FAIL ${e}\n${e.stack}`);
        System.exit(1);
    }
})();
loop.run();
