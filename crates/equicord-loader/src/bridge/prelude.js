(function (host, manifest) {
    "use strict";

    const handlers = { before: new Map(), after: new Map() };
    const timers = new Map();
    const requests = new Map();
    const rendered = new Map();
    let renderWarned = false;
    const profileRendered = new Map();
    let profileWarned = false;
    let plugin = null;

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
        const id = host.requestId();
        requests.set(id, { resolve, reject });
        host.request(id, JSON.stringify({ method, path, body, headers }));
    });

    const fetch = (input, init = {}) => new Promise((resolve, reject) => {
        const url = String(input);
        if (!/^https:\/\/[^/?#\\]/.test(url)) throw new TypeError("fetch only reaches https:// URLs");
        const { method = "GET", headers = {}, body } = init;
        if (body != null && typeof body !== "string") throw new TypeError("body must be a string");
        const id = host.requestId();
        requests.set(id, { resolve, reject, url });
        host.fetch(id, JSON.stringify({ method: String(method).toUpperCase(), path: url, headers, body: body ?? null }));
    });

    const wellFormed = text => String(text).replace(/[\uD800-\uDFFF]/gu, String.fromCharCode(0xfffd));
    const hex = code => "%" + code.toString(16).toUpperCase().padStart(2, "0");
    const escape = (text, extra) => wellFormed(text)
        .replace(new RegExp(`[^\\x21-\\x7e]|[${extra}]`, "gu"), c => c.length === 1 && c < "\x80" ? hex(c.charCodeAt(0)) : encodeURIComponent(c));
    const decodeForm = text => text.replace(/\+/g, " ").replace(/(?:%[\da-fA-F]{2})+/g, run => {
        try {
            return decodeURIComponent(run);
        } catch {
            return run;
        }
    });
    const encodeForm = text => encodeURIComponent(wellFormed(text)).replace(/[!'()~]|%20/g, c => c === "%20" ? "+" : hex(c.charCodeAt(0)));

    const paramLists = new WeakMap();
    class URLSearchParams {
        constructor(init = "") {
            let list;
            if (init instanceof URLSearchParams) list = [...init];
            else if (init !== null && typeof init === "object") {
                list = (Symbol.iterator in init ? [...init] : Object.entries(init)).map(pair => {
                    if (pair.length !== 2) throw new TypeError("each pair needs a name and a value");
                    return [wellFormed(pair[0]), wellFormed(pair[1])];
                });
            } else {
                list = String(init).replace(/^\?/, "").split("&").filter(Boolean).map(pair => {
                    const at = pair.indexOf("=");
                    return at < 0 ? [decodeForm(pair), ""] : [decodeForm(pair.slice(0, at)), decodeForm(pair.slice(at + 1))];
                });
            }
            paramLists.set(this, { list, update: null });
        }
        #changed() {
            paramLists.get(this).update?.(this.toString());
        }
        get size() {
            return paramLists.get(this).list.length;
        }
        append(name, value) {
            paramLists.get(this).list.push([wellFormed(name), wellFormed(value)]);
            this.#changed();
        }
        delete(name, value) {
            const state = paramLists.get(this);
            state.list = state.list.filter(([key, other]) => key !== String(name) || value !== undefined && other !== String(value));
            this.#changed();
        }
        get(name) {
            return paramLists.get(this).list.find(([key]) => key === String(name))?.[1] ?? null;
        }
        getAll(name) {
            return paramLists.get(this).list.filter(([key]) => key === String(name)).map(([, value]) => value);
        }
        has(name, value) {
            return paramLists.get(this).list.some(([key, other]) => key === String(name) && (value === undefined || other === String(value)));
        }
        set(name, value) {
            const state = paramLists.get(this);
            const at = state.list.findIndex(([key]) => key === String(name));
            if (at < 0) state.list.push([wellFormed(name), wellFormed(value)]);
            else {
                state.list = state.list.filter(([key], index) => index <= at || key !== String(name));
                state.list[at] = [wellFormed(name), wellFormed(value)];
            }
            this.#changed();
        }
        sort() {
            paramLists.get(this).list.sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0);
            this.#changed();
        }
        forEach(fn, self) {
            for (const [key, value] of this) fn.call(self, value, key, this);
        }
        *entries() {
            for (const [key, value] of paramLists.get(this).list) yield [key, value];
        }
        *keys() {
            for (const [key] of this.entries()) yield key;
        }
        *values() {
            for (const [, value] of this.entries()) yield value;
        }
        [Symbol.iterator]() {
            return this.entries();
        }
        toString() {
            return paramLists.get(this).list.map(([key, value]) => `${encodeForm(key)}=${encodeForm(value)}`).join("&");
        }
    }

    const ports = { "http:": "80", "https:": "443", "ws:": "80", "wss:": "443", "ftp:": "21", "file:": "" };
    const dots = path => {
        const segments = path.split("/").slice(1);
        const out = [];
        segments.forEach((segment, index) => {
            const dot = segment.replace(/%2e/gi, ".");
            const last = index === segments.length - 1;
            if (dot === "..") {
                out.pop();
                if (last) out.push("");
            } else if (dot === ".") {
                if (last) out.push("");
            } else out.push(segment);
        });
        return "/" + out.join("/");
    };
    const splitTail = text => {
        const hashAt = text.indexOf("#");
        const hash = hashAt < 0 ? null : text.slice(hashAt + 1);
        if (hashAt >= 0) text = text.slice(0, hashAt);
        const searchAt = text.indexOf("?");
        const search = searchAt < 0 ? null : text.slice(searchAt + 1);
        return [searchAt < 0 ? text : text.slice(0, searchAt), search, hash];
    };
    const authority = (parts, text) => {
        const at = text.lastIndexOf("@");
        if (at >= 0) {
            const userinfo = text.slice(0, at);
            const colon = userinfo.indexOf(":");
            parts.username = escape(colon < 0 ? userinfo : userinfo.slice(0, colon), "\"#<>?`{}/:;=@[\\\\\\]^|");
            parts.password = colon < 0 ? "" : escape(userinfo.slice(colon + 1), "\"#<>?`{}/:;=@[\\\\\\]^|");
            text = text.slice(at + 1);
        }
        const match = /^(\[[^\]]*\]|[^:]*)(?::(.*))?$/s.exec(text);
        if (!match) return false;
        let [, hostname, port = ""] = match;
        if (/[\s#%/:<>?@[\\\]^|]/.test(hostname.replace(/^\[|\]$/g, "").replace(/:/g, "")) || hostname.startsWith("[") && !/^\[[\da-fA-F:.]+\]$/.test(hostname)) return false;
        if (!/^\d*$/.test(port) || port && Number(port) > 65535) return false;
        if (parts.protocol in ports) {
            hostname = hostname.toLowerCase();
            if (!hostname && parts.protocol !== "file:") return false;
        }
        port = port && String(Number(port));
        parts.hostname = hostname;
        parts.port = port === ports[parts.protocol] ? "" : port;
        return true;
    };
    const parseUrl = (input, base) => {
        const text = String(input).replace(/^[\0-\x20]+|[\0-\x20]+$/g, "").replace(/[\t\n\r]/g, "");
        const scheme = /^([a-zA-Z][a-zA-Z\d+.-]*):/.exec(text);
        const parts = { protocol: "", username: "", password: "", hostname: null, port: "", pathname: "", search: "", hash: "", opaque: false };
        let [rest, search, hash] = splitTail(scheme ? text.slice(scheme[0].length) : text);
        if (scheme) parts.protocol = scheme[1].toLowerCase() + ":";
        else {
            if (!base) return null;
            if (base.opaque && !text.startsWith("#")) return null;
            Object.assign(parts, base, { hash: "" });
        }
        const special = parts.protocol in ports;
        if (special) rest = rest.replace(/\\/g, "/");
        if (scheme && special && parts.protocol !== "file:") {
            const slashes = /^\/*/.exec(rest)[0].length;
            const end = rest.indexOf("/", slashes);
            if (!authority(parts, end < 0 ? rest.slice(slashes) : rest.slice(slashes, end))) return null;
            rest = end < 0 ? "" : rest.slice(end);
        } else if (rest.startsWith("//")) {
            const end = rest.indexOf("/", 2);
            parts.username = parts.password = "";
            if (!authority(parts, end < 0 ? rest.slice(2) : rest.slice(2, end))) return null;
            rest = end < 0 ? "" : rest.slice(end);
        } else if (scheme) {
            if (special) parts.hostname = "";
            else parts.opaque = true;
        } else if (rest) {
            if (!rest.startsWith("/")) rest = base.pathname.slice(0, base.pathname.lastIndexOf("/") + 1) + rest;
        } else {
            rest = base.pathname;
            if (search === null) search = base.search.slice(1) || null;
        }
        if (parts.opaque) parts.pathname = escape(rest.replace(/^\s+|\s+$/g, ""), "");
        else if (special || rest) parts.pathname = escape(dots(rest.startsWith("/") ? rest : "/" + rest), "\"<>`{}");
        else parts.pathname = "";
        parts.search = search ? "?" + escape(search, special ? "\"#<>'" : "\"#<>") : "";
        parts.hash = hash ? "#" + escape(hash, "\"<>`") : "";
        return parts;
    };

    class URL {
        #parts;
        #params = new URLSearchParams();
        constructor(url, base) {
            const root = base === undefined ? undefined : parseUrl(base);
            const parsed = root === null ? null : parseUrl(url, root);
            if (!parsed) throw new TypeError(`Invalid URL: ${url}`);
            this.#apply(parsed);
        }
        static canParse(url, base) {
            return URL.parse(url, base) !== null;
        }
        static parse(url, base) {
            try {
                return new URL(url, base);
            } catch {
                return null;
            }
        }
        #link() {
            const state = paramLists.get(this.#params);
            state.list = paramLists.get(new URLSearchParams(this.#parts.search)).list;
            state.update = query => this.#parts.search = query ? "?" + query : "";
        }
        #apply(parsed) {
            this.#parts = parsed;
            this.#link();
        }
        get href() {
            const { protocol, username, password, hostname, pathname, search, hash } = this.#parts;
            const userinfo = username || password ? username + (password ? ":" + password : "") + "@" : "";
            const authority = hostname === null ? "" : "//" + userinfo + this.host;
            return protocol + authority + pathname + search + hash;
        }
        set href(value) {
            const parsed = parseUrl(value);
            if (!parsed) throw new TypeError(`Invalid URL: ${value}`);
            this.#apply(parsed);
        }
        get origin() {
            return this.#parts.protocol in ports && this.#parts.protocol !== "file:" ? `${this.protocol}//${this.host}` : "null";
        }
        get protocol() {
            return this.#parts.protocol;
        }
        set protocol(value) {
            const scheme = /^[a-zA-Z][a-zA-Z\d+.-]*/.exec(String(value))?.[0].toLowerCase();
            const parsed = scheme && `${scheme}:` in ports === this.#parts.protocol in ports
                && parseUrl(`${scheme}:${this.href.slice(this.#parts.protocol.length)}`);
            if (parsed) this.#apply(parsed);
        }
        get username() {
            return this.#parts.username;
        }
        set username(value) {
            if (this.#parts.hostname) this.#parts.username = escape(value, "\"#<>?`{}/:;=@[\\\\\\]^|");
        }
        get password() {
            return this.#parts.password;
        }
        set password(value) {
            if (this.#parts.hostname) this.#parts.password = escape(value, "\"#<>?`{}/:;=@[\\\\\\]^|");
        }
        get host() {
            return (this.#parts.hostname ?? "") + (this.#parts.port ? ":" + this.#parts.port : "");
        }
        set host(value) {
            if (this.#parts.opaque) return;
            const parts = { ...this.#parts };
            if (authority(parts, String(value).split(/[/?#\\]/)[0])) this.#parts = parts;
        }
        get hostname() {
            return this.#parts.hostname ?? "";
        }
        set hostname(value) {
            if (this.#parts.opaque) return;
            const parts = { ...this.#parts };
            if (authority(parts, String(value).split(/[/?#\\:]/)[0] + (parts.port ? ":" + parts.port : ""))) this.#parts = parts;
        }
        get port() {
            return this.#parts.port;
        }
        set port(value) {
            const port = /^\d*/.exec(String(value))[0];
            if (this.#parts.hostname && Number(port) <= 65535) this.#parts.port = port && String(Number(port)) !== ports[this.#parts.protocol] ? String(Number(port)) : "";
        }
        get pathname() {
            return this.#parts.pathname;
        }
        set pathname(value) {
            if (this.#parts.opaque) return;
            const text = this.#parts.protocol in ports ? String(value).replace(/\\/g, "/") : String(value);
            const path = text.replace(/[?#]/g, c => hex(c.charCodeAt(0)));
            this.#parts.pathname = escape(dots(path.startsWith("/") ? path : "/" + path), "\"<>`{}");
        }
        get search() {
            return this.#parts.search;
        }
        set search(value) {
            const search = String(value).replace(/^\?/, "");
            this.#parts.search = search ? "?" + escape(search, this.#parts.protocol in ports ? "\"#<>'" : "\"#<>") : "";
            this.#link();
        }
        get searchParams() {
            return this.#params;
        }
        get hash() {
            return this.#parts.hash;
        }
        set hash(value) {
            const hash = String(value).replace(/^#/, "");
            this.#parts.hash = hash ? "#" + escape(hash, "\"<>`") : "";
        }
        toString() {
            return this.href;
        }
        toJSON() {
            return this.href;
        }
    }

    class TextEncoder {
        get encoding() {
            return "utf-8";
        }
        encode(text = "") {
            const bytes = [];
            for (const char of wellFormed(text)) {
                const code = char.codePointAt(0);
                if (code < 0x80) bytes.push(code);
                else if (code < 0x800) bytes.push(0xc0 | code >> 6, 0x80 | code & 63);
                else if (code < 0x10000) bytes.push(0xe0 | code >> 12, 0x80 | code >> 6 & 63, 0x80 | code & 63);
                else bytes.push(0xf0 | code >> 18, 0x80 | code >> 12 & 63, 0x80 | code >> 6 & 63, 0x80 | code & 63);
            }
            return new Uint8Array(bytes);
        }
    }

    class TextDecoder {
        #fatal;
        #ignoreBOM;
        constructor(label = "utf-8", { fatal = false, ignoreBOM = false } = {}) {
            if (!/^\s*(utf-?8|unicode-1-1-utf-8)\s*$/i.test(label)) throw new RangeError(`unsupported encoding ${label}`);
            this.#fatal = !!fatal;
            this.#ignoreBOM = !!ignoreBOM;
        }
        get encoding() {
            return "utf-8";
        }
        decode(input = new Uint8Array()) {
            const bytes = ArrayBuffer.isView(input)
                ? new Uint8Array(input.buffer, input.byteOffset, input.byteLength)
                : new Uint8Array(input);
            let text = "";
            for (let at = 0; at < bytes.length;) {
                const lead = bytes[at];
                const size = lead < 0x80 ? 1 : lead >= 0xc2 && lead < 0xe0 ? 2 : lead >= 0xe0 && lead < 0xf0 ? 3 : lead >= 0xf0 && lead < 0xf5 ? 4 : 0;
                let code = size === 1 ? lead : lead & (0xff >> (size + 1));
                let read = 1;
                while (size > 1 && read < size && (bytes[at + read] & 0xc0) === 0x80) code = code << 6 | bytes[at + read++] & 63;
                const valid = size > 0 && read === size && !(size === 3 && (code < 0x800 || code >= 0xd800 && code < 0xe000))
                    && !(size === 4 && (code < 0x10000 || code > 0x10ffff));
                if (!valid && this.#fatal) throw new TypeError("the data is not valid utf-8");
                text += valid ? String.fromCodePoint(code) : String.fromCharCode(0xfffd);
                at += valid ? size : Math.max(read, 1);
            }
            return !this.#ignoreBOM && text.charCodeAt(0) === 0xfeff ? text.slice(1) : text;
        }
    }

    const BASE64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    const invalidCharacter = message => Object.assign(new Error(message), { name: "InvalidCharacterError" });
    const btoa = data => {
        const text = String(data);
        if (/[^\0-\xff]/.test(text)) throw invalidCharacter("btoa takes Latin-1 text only");
        let out = "";
        for (let at = 0; at < text.length; at += 3) {
            const [a, b, c] = [0, 1, 2].map(offset => text.charCodeAt(at + offset));
            const word = a << 16 | (b || 0) << 8 | (c || 0);
            out += BASE64[word >> 18] + BASE64[word >> 12 & 63]
                + (Number.isNaN(b) ? "=" : BASE64[word >> 6 & 63]) + (Number.isNaN(c) ? "=" : BASE64[word & 63]);
        }
        return out;
    };
    const atob = data => {
        let text = String(data).replace(/[\t\n\f\r ]/g, "");
        if (text.length % 4 === 0) text = text.replace(/==?$/, "");
        if (text.length % 4 === 1 || /[^A-Za-z\d+/]/.test(text)) throw invalidCharacter("atob got invalid base64");
        let out = "";
        let bits = 0;
        let word = 0;
        for (const char of text) {
            word = word << 6 | BASE64.indexOf(char);
            bits += 6;
            if (bits >= 8) {
                bits -= 8;
                out += String.fromCharCode(word >> bits & 0xff);
            }
        }
        return out;
    };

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
        STRING: "string", NUMBER: "number", BIGINT: "bigint", BOOLEAN: "boolean", SELECT: "select", SLIDER: "slider",
        CUSTOM: "custom", TEXTAREA: "textarea", COLOR: "color", KEYBIND: "keybind", LIST: "list", KEYVALUE: "keyvalue",
        BUTTON: "button", INFO: "info",
    });
    const copy = value => value !== null && typeof value === "object" ? JSON.parse(JSON.stringify(value)) : value;
    const fallback = def => def.type === OptionType.SELECT
        ? def.default ?? (def.options.find(option => option.default) ?? def.options[0])?.value
        : copy(def.default) ?? {
            string: "", number: 0, bigint: 0n, boolean: false, slider: 0, textarea: "", color: "", keybind: "", list: [], keyvalue: [],
        }[def.type];
    const kindOf = def => def.type === OptionType.STRING && def.multiline ? OptionType.TEXTAREA : def.type;
    const deep = (value, save) => value !== null && typeof value === "object"
        ? new Proxy(value, {
            get: (target, key) => deep(target[key], save),
            set: (target, key, next) => {
                target[key] = next;
                save();
                return true;
            },
            deleteProperty: (target, key) => {
                delete target[key];
                save();
                return true;
            },
        })
        : value;

    const definePluginSettings = def => {
        for (const [key, option] of Object.entries(def)) {
            if (!/^[A-Za-z_]\w*$/.test(key) || key === "enabled") throw new TypeError(`invalid setting name ${key}`);
            if (!Object.values(OptionType).includes(option.type)) throw new TypeError(`setting ${key} has an unknown type`);
            if (option.type === OptionType.SELECT && !option.options?.length) throw new TypeError(`setting ${key} has no options`);
            if (option.type === OptionType.BUTTON && typeof option.onClick !== "function") throw new TypeError(`setting ${key} has no onClick`);
        }
        const store = new Proxy({}, {
            get: (_, key) => {
                if (!Object.hasOwn(def, key) || [OptionType.BUTTON, OptionType.INFO].includes(def[key].type)) return undefined;
                const stored = host.getSetting(key);
                const value = stored === undefined ? fallback(def[key]) : JSON.parse(stored);
                if (def[key].type === OptionType.BIGINT) return BigInt(value);
                return deep(value, () => host.setSetting(key, JSON.stringify(value)));
            },
            set: (_, key, value) => Object.hasOwn(def, key)
                && host.setSetting(key, JSON.stringify(def[key].type === OptionType.BIGINT ? String(value) : value)),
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
        const settings = Object.entries(definition.settings?.def ?? {}).map(([key, def]) => {
            const title = def.displayName ?? key.replace(/([a-z\d])([A-Z])/g, "$1 $2").replace(/^./, c => c.toUpperCase());
            return {
                key,
                type: kindOf(def),
                title,
                description: def.description ?? "",
                default: def.type === OptionType.BIGINT ? String(fallback(def)) : fallback(def),
                choices: def.type === OptionType.SLIDER
                    ? (def.markers ?? []).map(value => ({ label: String(value), value }))
                    : def.options?.map(({ label, value }) => ({ label, value })) ?? [],
                marks: def.type === OptionType.SLIDER,
                restartNeeded: !!def.restartNeeded,
                hidden: def.hidden === true,
                placeholder: def.placeholder ?? "",
                valuePlaceholder: def.valuePlaceholder ?? "",
                label: def.label ?? title,
                danger: !!def.danger,
                color: def.color,
                validated: typeof def.isValid === "function",
            };
        });
        host.defineSettings(JSON.stringify(settings));
        settingFlags();
    };
    const settingFlags = () => {
        const def = plugin?.settings?.def ?? {};
        const flag = (key, value) => typeof value === "function" ? !!guard(key, () => value.call(plugin.settings)) : value === true;
        const flags = {};
        for (const [key, option] of Object.entries(def)) {
            if (typeof option.hidden === "function" || option.disabled) {
                flags[key] = { hidden: flag(key, option.hidden), disabled: flag(key, option.disabled) };
            }
        }
        host.settingFlags(JSON.stringify(flags));
    };

    const modals = new Map();
    const modalSpec = options => ({
        title: String(options.title ?? ""),
        size: options.size,
        body: (options.body ?? []).map(part => ({
            type: kindOf(part),
            title: part.displayName ?? "",
            description: part.description ?? "",
            placeholder: part.placeholder ?? "",
            valuePlaceholder: part.valuePlaceholder ?? "",
            label: part.label ?? "",
            danger: !!part.danger,
            color: part.color,
            value: part.value,
            disabled: !!part.disabled,
            error: part.error,
            lines: part.lines,
            height: part.height,
        })),
        buttons: (options.buttons ?? []).map(button => ({ label: String(button.label ?? ""), danger: !!button.danger })),
    });
    const modal = Object.freeze({
        open(options) {
            const result = JSON.parse(host.openModal(JSON.stringify(modalSpec(options))));
            if ("error" in result) throw new Error(result.error);
            const id = result.value;
            const entry = { options };
            entry.handle = Object.freeze({
                close() {
                    if (modals.delete(id)) host.closeModal(id);
                },
                update(next) {
                    if (!modals.has(id)) return;
                    entry.options = { ...entry.options, ...next };
                    const error = host.updateModal(id, JSON.stringify(modalSpec(entry.options)));
                    if (error) throw new Error(error);
                },
            });
            modals.set(id, entry);
            return entry.handle;
        },
    });

    const STORE_METHODS = [
        "currentUser", "user", "guild", "guilds", "channel", "channels", "privateChannels", "dmChannelId", "member", "members",
        "role", "roles", "relationship", "relationships", "isFriend", "isBlocked", "presence", "voiceState", "voiceStates",
        "guildVoiceStates", "messages", "message", "typingUsers", "guildSettings", "isGuildMuted", "isChannelMuted", "isMuted",
        "readState", "hasUnread", "permissions", "guildPermissions", "can",
    ];
    const stores = Object.fromEntries(STORE_METHODS.map(method => [method, (...args) => {
        const plain = args.map(arg => typeof arg === "bigint" ? String(arg) : arg);
        const result = JSON.parse(host.queryStore(method, JSON.stringify(plain)));
        if ("error" in result) throw new Error(result.error);
        return result.value ?? undefined;
    }]));

    const DISCORD_EPOCH = 1420070400000n;
    let lastSnowflake = 0n;
    const snowflake = () => {
        const now = BigInt(Date.now()) - DISCORD_EPOCH << 22n;
        lastSnowflake = now > lastSnowflake ? now : lastSnowflake + 1n;
        return String(lastSnowflake);
    };
    const messagePath = (channelId, messageId) => `/channels/${channelId}/messages` + (messageId === undefined ? "" : `/${messageId}`);
    const reactionPath = (channelId, messageId, emoji, user) => `${messagePath(channelId, messageId)}/reactions/${encodeURIComponent(emoji)}/${user}`;
    const body = response => response.body;
    const menuItems = new Map();
    const menuAnswered = new Map();
    const menuProviders = new Map();
    let menuClicks = null;
    let menuOpens = null;
    const shownIn = (item, context) => typeof item?.visible !== "function" || !!item.visible.call(plugin, context);
    const menuChildren = (item, context) => item.type === "separator" ? [] : (item.children ?? []).filter(child => shownIn(child, context));
    const menuSpec = (item, context) => {
        if (item?.type === "separator") return { kind: "separator" };
        if (typeof item?.label !== "string") throw new TypeError("a menu item needs a label");
        const checked = typeof item.checked === "function" ? item.checked.call(plugin, context) : item.checked;
        return {
            label: item.label,
            kind: item.type === "radio" ? "radio" : checked !== undefined ? "checkbox" : "action",
            danger: !!item.danger,
            checked: !!checked,
            group: item.group === undefined ? undefined : String(item.group),
            children: menuChildren(item, context).map(child => menuSpec(child, context)),
        };
    };
    // In the order Rust hands out the ids: each row, then its children.
    const menuNodes = (item, context) => [item, ...menuChildren(item, context).flatMap(child => menuNodes(child, context))];
    const decides = item => typeof item?.visible === "function" || typeof item?.checked === "function" || (item?.children ?? []).some(decides);
    const onMenuOpen = ({ menu, serial, context }) => {
        const rows = [];
        for (const provider of menuProviders.get(menu) ?? []) {
            const given = guard("contextMenu", () => provider.call(plugin, context));
            if (given instanceof Promise) log.warn("a context menu function returned a promise, its rows are ignored");
            else for (const item of [given ?? []].flat()) if (shownIn(item, context)) rows.push(item);
        }
        const specs = guard("contextMenu", () => rows.map(item => menuSpec(item, context))) ?? [];
        const result = JSON.parse(host.answerMenu(serial, JSON.stringify(specs)));
        if ("error" in result) return log.error("contextMenu:", result.error);
        const nodes = rows.flatMap(item => menuNodes(item, context));
        result.value.forEach((id, index) => menuAnswered.set(id, nodes[index]));
        while (menuAnswered.size > 1024) menuAnswered.delete(menuAnswered.keys().next().value);
    };
    const onMenuClick = ({ id, context, checked }) => {
        const node = menuItems.get(id) ?? menuAnswered.get(id);
        return node?.onClick?.call(plugin, context, checked ?? undefined);
    };
    const contextMenu = Object.freeze({
        add(menu, item) {
            menu = String(menu);
            menuClicks ??= listen("after")("equicord:contextMenu", onMenuClick);
            if (typeof item === "function" || decides(item)) {
                const provider = typeof item === "function" ? item : () => [item];
                const error = host.provideMenu(menu, true);
                if (error) throw new Error(error);
                if (!menuProviders.has(menu)) menuProviders.set(menu, new Set());
                menuProviders.get(menu).add(provider);
                menuOpens ??= listen("after")("equicord:contextMenuOpen", onMenuOpen);
                return () => {
                    if (menuProviders.get(menu)?.delete(provider)) host.provideMenu(menu, false);
                };
            }
            const result = JSON.parse(host.addMenuItem(menu, JSON.stringify(menuSpec(item))));
            if ("error" in result) throw new Error(result.error);
            menuNodes(item).forEach((node, index) => menuItems.set(result.value[index], node));
            return () => {
                if (!menuItems.has(result.value[0])) return;
                for (const id of result.value) menuItems.delete(id);
                host.removeMenuItem(result.value[0]);
            };
        },
    });

    const chatBarButtons = new Map();
    let chatBarClicks = null;
    const showActive = (id, button) => host.setChatBarActive(id, !!guard("isActive", () => button.isActive?.()));
    const chatBar = Object.freeze({
        add(button) {
            if (typeof button?.icon !== "string" || typeof button.tooltip !== "string" || typeof button.onClick !== "function") {
                throw new TypeError("a chat bar button needs an icon, a tooltip and an onClick function");
            }
            const result = JSON.parse(host.addChatBarButton(button.icon, button.tooltip));
            if ("error" in result) throw new Error(result.error);
            chatBarButtons.set(result.value, button);
            showActive(result.value, button);
            chatBarClicks ??= listen("after")("equicord:chatBar", async ({ id }) => {
                const clicked = chatBarButtons.get(id);
                if (!clicked) return;
                const channelId = JSON.parse(host.action("getChannelId", "[]")).value ?? undefined;
                await guard("chat bar button", () => clicked.onClick({ channelId }));
                chatBar.refresh();
            });
            return () => {
                if (chatBarButtons.delete(result.value)) host.removeChatBarButton(result.value);
            };
        },
        refresh() {
            for (const [id, button] of chatBarButtons) showActive(id, button);
        },
    });

    const popoverButtons = new Map();
    let popoverClicks = null;
    const messagePopover = Object.freeze({
        add(button) {
            if (typeof button?.icon !== "string" || typeof button.label !== "string" || typeof button.onClick !== "function") {
                throw new TypeError("a message popover button needs an icon, a label and an onClick function");
            }
            const result = JSON.parse(host.addPopoverButton(button.icon, button.label));
            if ("error" in result) throw new Error(result.error);
            popoverButtons.set(result.value, button);
            popoverClicks ??= listen("after")("equicord:messagePopover", ({ id, messageId }) => {
                const clicked = popoverButtons.get(id);
                if (!clicked) return;
                const channelId = JSON.parse(host.action("getChannelId", "[]")).value ?? undefined;
                const message = (channelId && guard("stores", () => stores.message(channelId, messageId))) || { id: messageId, channel_id: channelId };
                guard("message popover button", () => clicked.onClick(message, { channelId, messageId }));
            });
            return () => {
                if (popoverButtons.delete(result.value)) host.removePopoverButton(result.value);
            };
        },
    });

    const chromeItems = new Map();
    let chromeClicks = null;
    const chromeActive = (id, item) => host.setChromeActive(id, !!guard("isActive", () => item.isActive?.()));
    const refreshChrome = (...bars) => {
        for (const [id, { bar, item }] of chromeItems) if (bars.includes(bar)) chromeActive(id, item);
    };
    const addChrome = (bar, item, what) => {
        const icon = typeof item?.icon === "string" ? item.icon : undefined;
        const text = typeof item?.text === "string" ? item.text : undefined;
        if (typeof item?.tooltip !== "string" || (icon ?? text) === undefined) throw new TypeError(`${what} needs a tooltip and an icon`);
        const result = JSON.parse(host.addChromeItem(bar, icon, text, item.tooltip));
        if ("error" in result) throw new Error(result.error);
        chromeItems.set(result.value, { bar, item });
        chromeActive(result.value, item);
        chromeClicks ??= listen("after")("equicord:chrome", async ({ id }) => {
            const clicked = chromeItems.get(id);
            if (typeof clicked?.item.onClick !== "function") return;
            const current = name => JSON.parse(host.action(name, "[]")).value ?? undefined;
            await guard(what, () => clicked.item.onClick({ channelId: current("getChannelId"), guildId: current("getGuildId") }));
            refreshChrome(clicked.bar);
        });
        return () => {
            if (chromeItems.delete(result.value)) host.removeChromeItem(result.value);
        };
    };
    const headerBar = Object.freeze({
        add: button => addChrome("header", button, "a header bar button"),
        refresh: () => refreshChrome("header"),
    });
    const userArea = Object.freeze({
        add: button => addChrome("userArea", button, "a user area button"),
        refresh: () => refreshChrome("userArea"),
    });
    const serverList = Object.freeze({
        add: item => addChrome(item?.position === "above" ? "above" : "below", item, "a server list item"),
        refresh: () => refreshChrome("above", "below"),
        rerender: guildId => host.rebadge(guildId == null ? undefined : String(guildId)),
    });

    const keybinds = new Map();
    let keybindPresses = null;
    const keybindsApi = Object.freeze({
        add({ keys, onPress, preventDefault = false } = {}) {
            if (typeof keys !== "string" || typeof onPress !== "function") {
                throw new TypeError("a keybind needs keys like \"ctrl+shift+k\" and an onPress function");
            }
            const result = JSON.parse(host.addKeybind(keys, !!preventDefault));
            if ("error" in result) throw new Error(result.error);
            keybinds.set(result.value, onPress);
            keybindPresses ??= listen("after")("equicord:keybind", ({ id, ...context }) => {
                const pressed = keybinds.get(id);
                if (pressed) guard("keybind", () => pressed.call(plugin, context));
            });
            return () => {
                if (keybinds.delete(result.value)) host.removeKeybind(result.value);
            };
        },
        onKey: handler => listen("after")("equicord:key", handler),
        modifiers: () => JSON.parse(host.keyModifiers()),
    });

    const notificationClicks = new Map();
    let notificationClickers = null;
    const notifications = Object.freeze({
        show({ title, body = "", icon, onClick } = {}) {
            const result = JSON.parse(host.showNotification(String(title ?? ""), String(body), icon == null ? undefined : String(icon)));
            if ("error" in result) throw new Error(result.error);
            if (typeof onClick !== "function") return;
            notificationClicks.set(result.value, onClick);
            while (notificationClicks.size > 256) notificationClicks.delete(notificationClicks.keys().next().value);
            notificationClickers ??= listen("after")("equicord:notificationClick", ({ id }) => {
                const clicked = notificationClicks.get(id);
                notificationClicks.delete(id);
                if (clicked) guard("notification click", () => clicked.call(plugin));
            });
        },
        toast(text) {
            if (!native.showToast) throw new Error("toasts are not available on this build");
            native.showToast(String(text));
        },
    });

    const native = {};
    for (const name of host.natives()) {
        native[name] = (...args) => {
            const result = JSON.parse(host.callNative(name, JSON.stringify(args)));
            if ("error" in result) throw new Error(result.error);
            return result.value ?? undefined;
        };
    }

    const action = (name, ...args) => {
        const result = JSON.parse(host.action(name, JSON.stringify(args)));
        if ("error" in result) throw new Error(result.error);
        return result.value ?? undefined;
    };
    const actionLater = (name, ...args) => new Promise((resolve, reject) => {
        const id = host.requestId();
        requests.set(id, { resolve, reject, action: true });
        host.actionLater(id, name, JSON.stringify(args));
    });

    const ApplicationCommandOptionType = Object.freeze({
        SUB_COMMAND: 1, SUB_COMMAND_GROUP: 2, STRING: 3, INTEGER: 4, BOOLEAN: 5, USER: 6, CHANNEL: 7, ROLE: 8,
        MENTIONABLE: 9, NUMBER: 10, ATTACHMENT: 11,
    });
    const ApplicationCommandInputType = Object.freeze({ BUILT_IN: 0, BUILT_IN_TEXT: 1, BUILT_IN_INTEGRATION: 2, BOT: 3, PLACEHOLDER: 4 });
    const Opt = ApplicationCommandOptionType;
    const commands = new Map();
    let commandSends = null;

    const sendBotMessage = (channelId, message = {}) => {
        const guildId = stores.channel(String(channelId))?.guild_id;
        const full = {
            id: snowflake(),
            channel_id: String(channelId),
            ...guildId && { guild_id: guildId },
            type: 0,
            content: "",
            flags: 64,
            timestamp: new Date().toISOString(),
            edited_timestamp: null,
            tts: false,
            mention_everyone: false,
            mentions: [],
            mention_roles: [],
            attachments: [],
            embeds: [],
            components: [],
            pinned: false,
            ...message,
            author: { id: "1", username: "Equicord", discriminator: "0000", global_name: null, avatar: null, bot: true, ...message.author },
        };
        equicord.gateway.dispatch("MESSAGE_CREATE", full);
        return full;
    };

    const findOption = (args, name, fallbackValue) => args.find(arg => arg.name === name)?.value ?? fallbackValue;

    const ids = {
        [Opt.USER]: /^(?:<@!?(\d+)>|(\d+))$/,
        [Opt.CHANNEL]: /^(?:<#(\d+)>|(\d+))$/,
        [Opt.ROLE]: /^(?:<@&(\d+)>|(\d+))$/,
        [Opt.MENTIONABLE]: /^(?:<@[!&]?(\d+)>|(\d+))$/,
    };
    const BOOLEANS = { true: true, yes: true, on: true, 1: true, false: false, no: false, off: false, 0: false };
    const convert = (option, raw) => {
        const choice = option.choices?.length && option.choices.find(choice => String(choice.value) === raw
            || [choice.name, choice.label, choice.displayName].some(name => name?.toLowerCase() === raw.toLowerCase()));
        if (choice) return choice.value;
        if (option.choices?.length) {
            throw new Error(`${option.name} must be one of ${option.choices.map(choice => choice.name ?? choice.label ?? choice.value).join(", ")}`);
        }
        switch (option.type) {
            case Opt.INTEGER:
                if (!/^-?\d+$/.test(raw)) throw new Error(`${option.name} must be a whole number`);
                return Number(raw);
            case Opt.NUMBER:
                if (raw === "" || !Number.isFinite(Number(raw))) throw new Error(`${option.name} must be a number`);
                return Number(raw);
            case Opt.BOOLEAN:
                if (!Object.hasOwn(BOOLEANS, raw.toLowerCase())) throw new Error(`${option.name} must be true or false`);
                return BOOLEANS[raw.toLowerCase()];
            case Opt.USER:
            case Opt.CHANNEL:
            case Opt.ROLE:
            case Opt.MENTIONABLE: {
                const match = ids[option.type].exec(raw);
                if (!match) throw new Error(`${option.name} must be a mention or an id`);
                return match[1] ?? match[2];
            }
            case Opt.ATTACHMENT:
                throw new Error(`${option.name} needs a file, which a typed command cannot carry`);
            default:
                return raw;
        }
    };
    const unquote = raw => /^"(?:[^"\\]|\\.)*"$/s.test(raw) ? raw.slice(1, -1).replace(/\\(.)/gs, "$1") : raw;

    const parseArguments = (options = [], text) => {
        const tokens = [...text.matchAll(/(?:([\p{L}\p{N}_-]+):)?(?:"(?:[^"\\]|\\.)*"|\S+)/gsu)].map(match => {
            const named = match[1] !== undefined && options.find(option => option.name === match[1].toLowerCase());
            return named
                ? { option: named, raw: unquote(match[0].slice(match[1].length + 1)) }
                : { start: match.index, end: match.index + match[0].length, raw: unquote(match[0]) };
        });
        const values = new Map(tokens.filter(token => token.option).map(token => [token.option, token.raw]));
        const positional = tokens.filter(token => !token.option);
        const open = options.filter(option => !values.has(option));
        open.forEach((option, index) => {
            if (!positional.length) return;
            const last = index === open.length - 1;
            if (last && option.type === Opt.STRING && positional.length > 1) {
                const tail = text.slice(positional[0].start, positional.at(-1).end);
                values.set(option, tokens.some(token => token.option) ? positional.map(token => token.raw).join(" ") : tail);
                positional.length = 0;
            } else values.set(option, positional.shift().raw);
        });
        if (positional.length) throw new Error(`Unexpected ${positional[0].raw}`);
        const missing = options.find(option => option.required && !values.has(option));
        if (missing) throw new Error(`${missing.name} is required`);
        return options.filter(option => values.has(option)).map(option => ({
            type: option.type, name: option.name, value: convert(option, values.get(option)), focused: undefined, options: [],
        }));
    };

    const runCommand = async (command, text, ctx, nonce) => {
        const guildId = ctx.channel.guild_id;
        // Phoenix keys the failed local echo of the cancelled send by its nonce.
        guard(`/${command.name}`, () => equicord.gateway.dispatch("MESSAGE_DELETE", { id: nonce, channel_id: ctx.channel.id, ...guildId && { guild_id: guildId } }));
        let target = command;
        let args;
        try {
            if (command.options?.[0]?.type === Opt.SUB_COMMAND) {
                const name = /^\S*/.exec(text)[0].toLowerCase();
                const sub = command.options.find(option => option.name === name);
                if (!sub) throw new Error(`Pick one of ${command.options.map(option => option.name).join(", ")}`);
                target = { ...command, ...sub, execute: sub.execute ?? command.execute };
                text = text.slice(name.length).trimStart();
            }
            args = parseArguments(target.options, text);
        } catch (error) {
            return sendBotMessage(ctx.channel.id, { content: `/${command.name}: ${error.message}` });
        }
        try {
            const result = await target.execute(args, ctx);
            if ((command.inputType ?? ApplicationCommandInputType.BUILT_IN_TEXT) === ApplicationCommandInputType.BUILT_IN_TEXT && result?.content) {
                await equicord.messages.send(ctx.channel.id, result.content, { nonce });
            }
        } catch (error) {
            log.error(`/${command.name}:`, error);
            sendBotMessage(ctx.channel.id, {
                content: `An error occurred while running /${command.name}:\n\`\`\`\n${error instanceof Error ? error.message : String(error)}\n\`\`\``,
            });
        }
    };

    const onCommandSend = message => {
        const match = /^\/([^\s/]+)(?:\s+([\s\S]*))?$/u.exec(message.content);
        const command = match && commands.get(match[1].toLowerCase());
        if (!command) return;
        const channel = stores.channel(message.channelId) ?? { id: message.channelId };
        const ctx = { channel, guild: channel.guild_id ? stores.guild(channel.guild_id) : undefined };
        if (command.predicate && !guard(`/${command.name} predicate`, () => command.predicate(ctx))) return;
        setTimeout(runCommand, 0, command, (match[2] ?? "").trim(), ctx, message.nonce);
        return false;
    };

    const registerCommand = command => {
        if (typeof command?.name !== "string" || !/^[-_\p{L}\p{N}]{1,32}$/u.test(command.name) || command.name !== command.name.toLowerCase()) {
            throw new TypeError("a command name is 1 to 32 lowercase letters, digits, - or _");
        }
        if (typeof command.execute !== "function" && !command.options?.every(option => option.type === Opt.SUB_COMMAND && option.execute)) {
            throw new TypeError(`command ${command.name} needs an execute function`);
        }
        if (command.options?.[0]?.type === Opt.SUB_COMMAND && !command.options.every(option => option.type === Opt.SUB_COMMAND)) {
            throw new TypeError("When specifying sub-command options, all options must be sub-commands.");
        }
        if (commands.has(command.name)) throw new Error(`Command '${command.name}' already exists.`);
        commands.set(command.name, command);
        commandSends ??= listen("before")("equicord:send", onCommandSend);
        return () => commands.get(command.name) === command && unregisterCommand(command.name);
    };
    const unregisterCommand = name => commands.delete(name);

    const equicord = Object.freeze({
        name: manifest.name,
        manifest: Object.freeze(manifest),
        OptionType,
        definePlugin,
        definePluginSettings,
        log,
        storage,
        gateway: Object.freeze({
            before: listen("before"),
            on: listen("after"),
            dispatch(event, data) {
                const error = host.dispatch(String(event), JSON.stringify(data));
                if (error) throw new Error(error);
            },
        }),
        RestAPI: Object.freeze({
            get: request("GET"), post: request("POST"), put: request("PUT"), patch: request("PATCH"), del: request("DELETE"),
        }),
        native: Object.freeze(native),
        contextMenu,
        chatBar,
        messagePopover,
        headerBar,
        userArea,
        serverList,
        channelList: Object.freeze({
            rerender: channelId => host.rerenderChannels(channelId == null ? undefined : String(channelId)),
        }),
        keybinds: keybindsApi,
        notifications,
        messages: Object.freeze({
            onBeforeSend: handler => listen("before")("equicord:send", message => {
                if (handler(message.channelId, message)?.cancel) return false;
                return message;
            }),
            onBeforeEdit: handler => listen("before")("equicord:edit", message => {
                if (handler(message.channelId, message.messageId, message)?.cancel) return false;
                return message;
            }),
            send(channelId, content, options = {}) {
                const { messageReference, allowedMentions, flags, stickerIds, nonce, tts } = options;
                return request("POST")({
                    url: messagePath(channelId),
                    body: {
                        content,
                        nonce: nonce ?? snowflake(),
                        tts: !!tts,
                        flags,
                        sticker_ids: stickerIds,
                        allowed_mentions: allowedMentions,
                        message_reference: messageReference && { fail_if_not_exists: false, ...messageReference },
                    },
                }).then(body);
            },
            edit: (channelId, messageId, edit) => request("PATCH")({
                url: messagePath(channelId, messageId),
                body: typeof edit === "string" ? { content: edit } : edit,
            }).then(body),
            delete: (channelId, messageId) => request("DELETE")(messagePath(channelId, messageId)).then(() => undefined),
            react: (channelId, messageId, emoji) => request("PUT")(reactionPath(channelId, messageId, emoji, "@me")).then(() => undefined),
            unreact: (channelId, messageId, emoji, userId = "@me") =>
                request("DELETE")(reactionPath(channelId, messageId, emoji, userId)).then(() => undefined),
            fetch: (channelId, query = {}) => request("GET")({ url: messagePath(channelId), query }).then(body),
            rerender(messageId) {
                host.rerender(messageId === undefined ? undefined : String(messageId));
            },
        }),
        actions: Object.freeze({
            getChannelId: () => action("getChannelId"),
            onChannelSelect: handler => listen("after")("equicord:channelSelect", data => handler(data.channelId, data.messageId ?? undefined)),
            openChannel: (channelId, guildId) => action("openChannel", String(channelId), guildId == null ? null : String(guildId)),
            jumpToMessage: (channelId, messageId, guildId) =>
                action("jumpToMessage", String(channelId), String(messageId), guildId == null ? null : String(guildId)),
            openDm: userId => action("openDm", String(userId)),
            copyToClipboard: text => action("copyToClipboard", String(text)),
            openUrl: url => action("openUrl", String(url)),
            toggleSelfMute: () => action("toggleSelfMute"),
            toggleSelfDeaf: () => action("toggleSelfDeaf"),
            getGuildId: () => action("getGuildId"),
            onGuildSelect: handler => listen("after")("equicord:guildSelect", data => handler(data.guildId ?? undefined)),
            getVoiceChannelId: () => action("getVoiceChannelId"),
            joinVoiceChannel: channelId => action("joinVoiceChannel", String(channelId)),
            leaveVoiceChannel: () => action("leaveVoiceChannel"),
            setStatus: (status, expiresInMs) => action("setStatus", String(status), expiresInMs ?? null),
            setCustomStatus: (text, { emoji, clearAfter } = {}) =>
                action("setCustomStatus", String(text), emoji == null || typeof emoji === "string" ? emoji ?? null : { id: String(emoji.id), name: String(emoji.name ?? "") }, clearAfter ?? null),
            soundNames: () => action("soundNames"),
            playSound: name => action("playSound", String(name)),
            playAudio: (source, volume = 1) =>
                actionLater("playAudio", typeof source === "string" ? source : Array.from(source instanceof ArrayBuffer ? new Uint8Array(source) : source), Number(volume)),
            readClipboard: () => actionLater("readClipboard"),
        }),
        composer: Object.freeze({
            getText: () => action("getText"),
            setText: text => action("setText", String(text)),
            insertText: text => action("insertText", String(text)),
        }),
        profiles: Object.freeze({
            rerender(userId) {
                host.rerenderProfiles(userId === undefined ? undefined : String(userId));
            },
        }),
        users: Object.freeze({
            get(id) {
                const user = host.getUser(String(id));
                return user ? JSON.parse(user) : undefined;
            },
        }),
        stores: Object.freeze(stores),
        modal,
        commands: Object.freeze({
            register: registerCommand,
            unregister: unregisterCommand,
            sendBotMessage,
            findOption,
            ApplicationCommandOptionType,
            ApplicationCommandInputType,
            OptionalMessageOption: Object.freeze({ name: "message", description: "Your message", type: Opt.STRING, required: false }),
            RequiredMessageOption: Object.freeze({ name: "message", description: "Your message", type: Opt.STRING, required: true }),
        }),
    });

    const define = (name, value) => Object.defineProperty(globalThis, name, { value, enumerable: false });
    define("equicord", equicord);
    define("console", Object.freeze({ ...log, log: log.info, debug: log.info }));
    define("setTimeout", schedule(false));
    define("setInterval", schedule(true));
    define("clearTimeout", cancel);
    define("clearInterval", cancel);
    define("fetch", fetch);
    define("URL", URL);
    define("URLSearchParams", URLSearchParams);
    define("TextEncoder", TextEncoder);
    define("TextDecoder", TextDecoder);
    define("atob", atob);
    define("btoa", btoa);

    return {
        ready: () => plugin !== null,
        start() {
            for (const kind of ["before", "after"]) {
                const listed = (kind === "before" ? plugin.gatewayBefore : plugin.gateway) ?? {};
                for (const [event, handler] of Object.entries(listed)) listen(kind)(event, handler.bind(plugin));
            }
            if (plugin.onBeforeMessageSend) equicord.messages.onBeforeSend(plugin.onBeforeMessageSend.bind(plugin));
            if (plugin.onBeforeMessageEdit) equicord.messages.onBeforeEdit(plugin.onBeforeMessageEdit.bind(plugin));
            for (const [menu, items] of Object.entries(plugin.contextMenus ?? {})) {
                for (const item of [items].flat()) guard(`contextMenus.${menu}`, () => contextMenu.add(menu, item));
            }
            const button = plugin.chatBarButton;
            if (button) {
                guard("chatBarButton", () => chatBar.add({ ...button, onClick: button.onClick?.bind(plugin), isActive: button.isActive?.bind(plugin) }));
            }
            const popover = plugin.messagePopoverButton;
            if (popover) guard("messagePopoverButton", () => messagePopover.add({ ...popover, onClick: popover.onClick?.bind(plugin) }));
            for (const [field, chrome] of [["headerBarButton", headerBar], ["userAreaButton", userArea], ["serverListItem", serverList]]) {
                const item = plugin[field];
                if (item) guard(field, () => chrome.add({ ...item, onClick: item.onClick?.bind(plugin), isActive: item.isActive?.bind(plugin) }));
            }
            if (plugin.renderMessage) host.renders(true);
            if (plugin.renderProfile) host.profileRenders("profile", true);
            if (plugin.renderMember) host.profileRenders("member", true);
            if (plugin.renderGuild) host.badges(true);
            if (plugin.renderChannel) host.channelRenders(true);
            for (const command of plugin.commands ?? []) guard(`command ${command?.name}`, () => registerCommand(command));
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
            menuItems.clear();
            menuAnswered.clear();
            menuProviders.clear();
            menuClicks = null;
            chatBarButtons.clear();
            chatBarClicks = null;
            popoverButtons.clear();
            popoverClicks = null;
            menuOpens = null;
            chromeItems.clear();
            chromeClicks = null;
            rendered.clear();
            profileRendered.clear();
            commands.clear();
            commandSends = null;
            modals.clear();
        },
        render(json) {
            const { message, channelId, guildId } = JSON.parse(json);
            const result = guard("renderMessage", () => plugin.renderMessage?.(message, { channelId, guildId }));
            rendered.delete(message.id);
            if (result instanceof Promise) {
                if (!renderWarned) log.warn("renderMessage returned a promise, its answer is ignored");
                renderWarned = true;
                return undefined;
            }
            if (!result) return undefined;
            rendered.set(message.id, result);
            if (rendered.size > 2048) rendered.delete(rendered.keys().next().value);
            const click = (fn, key) => typeof fn === "function" ? key : undefined;
            const text = value => typeof value === "string" ? value : undefined;
            return JSON.stringify({
                content: text(result.content),
                authorName: text(result.authorName),
                authorColor: text(result.authorColor),
                decorations: (result.decorations ?? []).map((decoration, i) => ({
                    text: String(decoration.text ?? ""),
                    icon: text(decoration.icon),
                    color: text(decoration.color),
                    tooltip: text(decoration.tooltip),
                    position: text(decoration.position),
                    click: click(decoration.onClick, `d${i}`),
                })),
                accessories: (result.accessories ?? []).map((accessory, i) => ({
                    text: String(accessory.text ?? ""),
                    color: text(accessory.color),
                    buttons: (accessory.buttons ?? []).map((button, j) => ({
                        label: String(button.label ?? ""),
                        click: click(button.onClick, `a${i}.${j}`),
                    })),
                })),
            });
        },
        click(messageId, key) {
            const result = rendered.get(messageId);
            const [, kind, i, j] = /^([da])(\d+)(?:\.(\d+))?$/.exec(key) ?? [];
            const fn = kind === "d" ? result?.decorations?.[i]?.onClick : result?.accessories?.[i]?.buttons?.[j]?.onClick;
            if (typeof fn === "function") guard("click", () => fn());
        },
        renderProfile(json) {
            const { surface, user, userId, guildId, member } = JSON.parse(json);
            const isMember = surface === "member";
            const context = isMember ? { userId, guildId, member, type: guildId ? "guild" : "dm" } : { userId, guildId, member };
            const result = guard(isMember ? "renderMember" : "renderProfile", () =>
                isMember ? plugin.renderMember?.(user, context) : plugin.renderProfile?.(user, context));
            const key = `${surface}:${userId}`;
            profileRendered.delete(key);
            if (result instanceof Promise) {
                if (!profileWarned) log.warn(`${isMember ? "renderMember" : "renderProfile"} returned a promise, its answer is ignored`);
                profileWarned = true;
                return undefined;
            }
            if (!result) return undefined;
            profileRendered.set(key, result);
            if (profileRendered.size > 1024) profileRendered.delete(profileRendered.keys().next().value);
            const click = (fn, key) => typeof fn === "function" ? key : undefined;
            const text = value => typeof value === "string" ? value : undefined;
            const badge = (badge, key) => ({
                text: text(badge.text),
                icon: text(badge.icon),
                image: text(badge.image),
                color: text(badge.color),
                tooltip: text(badge.tooltip),
                click: click(badge.onClick, key),
            });
            return JSON.stringify({
                sections: (result.sections ?? []).map((section, i) => ({
                    title: text(section.title),
                    lines: (section.lines ?? []).map(line => typeof line === "string"
                        ? { text: line }
                        : { text: String(line.text ?? ""), color: text(line.color) }),
                    buttons: (section.buttons ?? []).map((button, j) => ({
                        label: String(button.label ?? ""),
                        click: click(button.onClick, `s${i}.${j}`),
                    })),
                })),
                badges: (result.badges ?? []).map((entry, i) => badge(entry, `b${i}`)),
                decorations: (result.decorations ?? []).map(entry => ({ text: text(entry.text) })),
            });
        },
        profileClick(surface, userId, key) {
            const result = profileRendered.get(`${surface}:${userId}`);
            const [, kind, i, j] = /^([sb])(\d+)(?:\.(\d+))?$/.exec(key) ?? [];
            const fn = kind === "s" ? result?.sections?.[i]?.buttons?.[j]?.onClick : result?.badges?.[i]?.onClick;
            if (typeof fn === "function") guard("click", () => fn());
        },
        badge(json) {
            const result = guard("renderGuild", () => plugin.renderGuild?.(JSON.parse(json)));
            if (!result || result instanceof Promise) return undefined;
            return JSON.stringify(result);
        },
        renderChannel(json) {
            const { channel, channelId, guildId } = JSON.parse(json);
            const result = guard("renderChannel", () => plugin.renderChannel?.(channel, { channelId, guildId }));
            if (!result || result instanceof Promise) return undefined;
            const text = value => typeof value === "string" ? value : undefined;
            return JSON.stringify({
                decorations: (result.decorations ?? []).map(entry => ({ text: text(entry?.text), color: text(entry?.color), tooltip: text(entry?.tooltip) })),
                hidden: result.hidden === true,
                name: text(result.name),
            });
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
            const { resolve, reject, url, action } = requests.get(id) ?? {};
            requests.delete(id);
            if (!resolve) return;
            const { error, status, headers, text, value } = JSON.parse(json);
            if (error !== undefined) return reject(new Error(error));
            if (action) return resolve(value ?? undefined);
            if (url !== undefined) {
                const named = new Map(Object.entries(headers).map(([name, value]) => [name.toLowerCase(), value]));
                return resolve(Object.freeze({
                    url,
                    status,
                    ok: status >= 200 && status < 300,
                    headers: Object.freeze({ get: name => named.get(String(name).toLowerCase()) ?? null, has: name => named.has(String(name).toLowerCase()) }),
                    text: async () => text,
                    json: async () => JSON.parse(text),
                }));
            }
            let body;
            try {
                body = JSON.parse(text);
            } catch { }
            const response = { status, ok: status >= 200 && status < 300, headers, body, text };
            if (response.ok) resolve(response);
            else reject(Object.assign(new Error(`request failed with status ${status}`), response));
        },
        settingChanged(key, running) {
            const def = plugin?.settings?.def[key];
            if (running && def?.onChange) guard(`onChange ${key}`, () => def.onChange(plugin.settings.store[key]));
            settingFlags();
        },
        ui(json) {
            const event = JSON.parse(json);
            const settings = plugin?.settings;
            const option = settings?.def[event.key];
            const entry = modals.get(event.id);
            if (event.kind === "click" && typeof option?.onClick === "function") {
                guard(`onClick ${event.key}`, () => option.onClick.call(settings));
            } else if (event.kind === "validate" && typeof option?.isValid === "function") {
                const value = option.type === OptionType.BIGINT ? BigInt(event.value) : event.value;
                const answer = guard(`isValid ${event.key}`, () => option.isValid.call(settings, value));
                if (answer === true) guard(`isValid ${event.key}`, () => settings.store[event.key] = value);
                host.settingError(event.key, answer === true ? null : typeof answer === "string" ? answer : "Invalid input provided");
            } else if (event.kind === "part" && entry) {
                const part = entry.options.body?.[event.index];
                if (event.value == null) guard("modal", () => part?.onClick?.());
                else if (part) {
                    part.value = event.value;
                    guard("modal", () => part.onChange?.(event.value));
                }
            } else if (event.kind === "button" && entry) {
                const button = entry.options.buttons?.[event.index];
                if (guard("modal", () => button?.onClick?.()) === false) return;
                entry.handle.close();
                guard("modal", () => entry.options.onClose?.());
            } else if (event.kind === "closed" && modals.delete(event.id)) {
                guard("modal", () => entry.options.onClose?.());
            }
        },
    };
})
