(function () {
    "use strict";

    let urlApis = null;
    const getUrlApis = () => {
        if (urlApis) return urlApis;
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
        urlApis = { URL, URLSearchParams };
        return urlApis;
    };

    let codecApis = null;
    const getCodecApis = () => {
        if (codecApis) return codecApis;
        const wellFormed = text => String(text).replace(/[\uD800-\uDFFF]/gu, String.fromCharCode(0xfffd));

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
        codecApis = { TextEncoder, TextDecoder, atob, btoa };
        return codecApis;
    };

    const defineLazy = (name, getter) => Object.defineProperty(globalThis, name, {
        configurable: true,
        enumerable: false,
        get() {
            const value = getter();
            Object.defineProperty(globalThis, name, { value, enumerable: false });
            return value;
        },
    });
    defineLazy("URL", () => getUrlApis().URL);
    defineLazy("URLSearchParams", () => getUrlApis().URLSearchParams);
    defineLazy("TextEncoder", () => getCodecApis().TextEncoder);
    defineLazy("TextDecoder", () => getCodecApis().TextDecoder);
    defineLazy("atob", () => getCodecApis().atob);
    defineLazy("btoa", () => getCodecApis().btoa);
})();
