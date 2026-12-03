(function (host, manifest) {
    "use strict";

    const handlers = { before: new Map(), after: new Map() };
    const timers = new Map();
    const requests = new Map();
    let plugin = null;
    let nextRequest = 1;

    const format = value => {
        if (typeof value === "string") return value;
        if (value instanceof Error) return value.stack ? `${value}\n${value.stack}`.trimEnd() : String(value);
        try {
            return JSON.stringify(value) ?? String(value);
        } catch {
            return String(value);
        }
    };
    const logger = level => (...args) => host.log(level, args.map(format).join(" "));
    const log = Object.freeze({ info: logger("info"), warn: logger("warn"), error: logger("error") });
    const guard = (what, fn) => {
        try {
            const result = fn();
            if (result instanceof Promise) result.catch(error => log.error(`${what}:`, error));
            return result;
        } catch (error) {
            log.error(`${what}:`, error);
        }
    };

    const listen = kind => (event, handler) => {
        if (typeof event !== "string" || typeof handler !== "function") throw new TypeError("expected an event name and a function");
        const map = handlers[kind];
        const entry = { handler, warned: false };
        if (!map.has(event)) {
            map.set(event, new Set());
            host.subscribe(kind, event);
        }
        map.get(event).add(entry);
        return () => {
            const set = map.get(event);
            if (!set?.delete(entry) || set.size) return;
            map.delete(event);
            host.unsubscribe(kind, event);
        };
    };

    const request = method => options => new Promise((resolve, reject) => {
        const { url, query, body, headers } = typeof options === "string" ? { url: options } : options;
        if (typeof url !== "string" || !url.startsWith("/") || url.startsWith("//")) {
            throw new TypeError("url must be an API path like /users/@me");
        }
        let path = url;
        const pairs = Object.entries(query ?? {})
            .filter(([, value]) => value != null)
            .map(([key, value]) => `${encodeURIComponent(key)}=${encodeURIComponent(value)}`);
        if (pairs.length) path += (path.includes("?") ? "&" : "?") + pairs.join("&");
        const id = nextRequest++;
        requests.set(id, { resolve, reject });
        host.request(id, JSON.stringify({ method, path, body, headers }));
    });

    const schedule = repeat => (fn, delay, ...args) => {
        if (typeof fn !== "function") throw new TypeError("expected a function");
        const wait = Math.max(Number(delay) || 0, repeat ? 10 : 0);
        const id = host.setTimer(wait);
        timers.set(id, { fn, args, repeat: repeat ? wait : -1 });
        return id;
    };
    const cancel = id => {
        if (timers.delete(id)) host.clearTimer(id);
    };

    let data = null;
    const loadData = () => data ??= JSON.parse(host.readStorage() ?? "{}");
    const storage = Object.freeze({
        get(key, fallback) {
            const values = loadData();
            return Object.hasOwn(values, key) ? values[key] : fallback;
        },
        set(key, value) {
            loadData()[key] = value;
            host.writeStorage(JSON.stringify(data));
        },
        delete(key) {
            delete loadData()[key];
            host.writeStorage(JSON.stringify(data));
        },
    });

    const OptionType = Object.freeze({
        STRING: "string", NUMBER: "number", BOOLEAN: "boolean", SELECT: "select", SLIDER: "slider",
    });
    const fallback = def => def.type === OptionType.SELECT
        ? def.default ?? (def.options.find(option => option.default) ?? def.options[0])?.value
        : def.default ?? { string: "", number: 0, boolean: false, slider: 0 }[def.type];

    const definePluginSettings = def => {
        for (const [key, option] of Object.entries(def)) {
            if (!/^[A-Za-z_]\w*$/.test(key) || key === "enabled") throw new TypeError(`invalid setting name ${key}`);
            if (!Object.values(OptionType).includes(option.type)) throw new TypeError(`setting ${key} has an unknown type`);
            if (option.type === OptionType.SELECT && !option.options?.length) throw new TypeError(`setting ${key} has no options`);
        }
        const store = new Proxy({}, {
            get: (_, key) => {
                if (!Object.hasOwn(def, key)) return undefined;
                const value = host.getSetting(key);
                return value === undefined ? fallback(def[key]) : JSON.parse(value);
            },
            set: (_, key, value) => Object.hasOwn(def, key) && host.setSetting(key, JSON.stringify(value)),
            has: (_, key) => Object.hasOwn(def, key),
            ownKeys: () => Reflect.ownKeys(def),
            getOwnPropertyDescriptor: (_, key) => Object.hasOwn(def, key)
                ? { enumerable: true, configurable: true, value: store[key] }
                : undefined,
        });
        return Object.freeze({ def, store });
    };

    const definePlugin = definition => {
        if (plugin) throw new Error("definePlugin was already called");
        plugin = definition;
        const settings = Object.entries(definition.settings?.def ?? {}).map(([key, def]) => ({
            key,
            label: key.replace(/([a-z\d])([A-Z])/g, "$1 $2").replace(/^./, c => c.toUpperCase()),
            description: def.description ?? "",
            default: fallback(def),
            choices: def.type === OptionType.SLIDER
                ? (def.markers ?? []).map(value => ({ label: String(value), value }))
                : def.options?.map(({ label, value }) => ({ label, value })) ?? [],
            marks: def.type === OptionType.SLIDER,
            restartNeeded: !!def.restartNeeded,
            hidden: !!def.hidden,
        }));
        host.defineSettings(JSON.stringify(settings));
    };

    const native = {};
    for (const name of host.natives()) {
        native[name] = (...args) => {
            const result = JSON.parse(host.callNative(name, JSON.stringify(args)));
            if ("error" in result) throw new Error(result.error);
            return result.value ?? undefined;
        };
    }

    const equicord = Object.freeze({
        name: manifest.name,
        manifest: Object.freeze(manifest),
        OptionType,
        definePlugin,
        definePluginSettings,
        log,
        storage,
        gateway: Object.freeze({ before: listen("before"), on: listen("after") }),
        RestAPI: Object.freeze({
            get: request("GET"), post: request("POST"), put: request("PUT"), patch: request("PATCH"), del: request("DELETE"),
        }),
        native: Object.freeze(native),
        messages: Object.freeze({
            onBeforeSend: handler => listen("before")("equicord:send", message => {
                if (handler(message.channelId, message)?.cancel) return false;
                return message;
            }),
            onBeforeEdit: handler => listen("before")("equicord:edit", message => {
                if (handler(message.channelId, message.messageId, message)?.cancel) return false;
                return message;
            }),
        }),
        users: Object.freeze({
            get(id) {
                const user = host.getUser(String(id));
                return user ? JSON.parse(user) : undefined;
            },
        }),
    });

    const define = (name, value) => Object.defineProperty(globalThis, name, { value, enumerable: false });
    define("equicord", equicord);
    define("console", Object.freeze({ ...log, log: log.info, debug: log.info }));
    define("setTimeout", schedule(false));
    define("setInterval", schedule(true));
    define("clearTimeout", cancel);
    define("clearInterval", cancel);

    return {
        ready: () => plugin !== null,
        start() {
            for (const kind of ["before", "after"]) {
                const listed = (kind === "before" ? plugin.gatewayBefore : plugin.gateway) ?? {};
                for (const [event, handler] of Object.entries(listed)) listen(kind)(event, handler.bind(plugin));
            }
            if (plugin.onBeforeMessageSend) equicord.messages.onBeforeSend(plugin.onBeforeMessageSend.bind(plugin));
            if (plugin.onBeforeMessageEdit) equicord.messages.onBeforeEdit(plugin.onBeforeMessageEdit.bind(plugin));
            const result = plugin.start?.();
            if (result instanceof Promise) result.catch(error => log.error("start:", error));
        },
        stop() {
            guard("stop", () => plugin.stop?.());
            for (const kind of ["before", "after"]) {
                for (const event of handlers[kind].keys()) host.unsubscribe(kind, event);
                handlers[kind].clear();
            }
            for (const id of timers.keys()) host.clearTimer(id);
            timers.clear();
        },
        before(event, json) {
            let value = JSON.parse(json);
            let changed = false;
            const wildcard = event.startsWith("equicord:") ? [] : handlers.before.get("*") ?? [];
            for (const entry of [...handlers.before.get(event) ?? [], ...wildcard]) {
                const result = guard(event, () => entry.handler(value, event));
                if (result === false) return false;
                if (result instanceof Promise) {
                    if (!entry.warned) log.warn(`${event}: a before handler returned a promise, its answer is ignored`);
                    entry.warned = true;
                } else if (result !== undefined) {
                    value = result;
                    changed = true;
                }
            }
            return changed ? JSON.stringify(value) : undefined;
        },
        after(event, json) {
            const listed = [...handlers.after.get(event) ?? [], ...handlers.after.get("*") ?? []];
            for (const { handler } of listed) guard(event, () => handler(JSON.parse(json), event));
        },
        timer(id) {
            const timer = timers.get(id);
            if (!timer) return;
            if (timer.repeat < 0) timers.delete(id);
            else host.restartTimer(id, timer.repeat);
            guard("timer", () => timer.fn(...timer.args));
        },
        settled(id, json) {
            const { resolve, reject } = requests.get(id) ?? {};
            requests.delete(id);
            if (!resolve) return;
            const { error, status, headers, text } = JSON.parse(json);
            if (error !== undefined) return reject(new Error(error));
            let body;
            try {
                body = JSON.parse(text);
            } catch { }
            const response = { status, ok: status >= 200 && status < 300, headers, body, text };
            if (response.ok) resolve(response);
            else reject(Object.assign(new Error(`request failed with status ${status}`), response));
        },
        settingChanged(key) {
            const def = plugin?.settings?.def[key];
            if (def?.onChange) guard(`onChange ${key}`, () => def.onChange(plugin.settings.store[key]));
        },
    };
})
