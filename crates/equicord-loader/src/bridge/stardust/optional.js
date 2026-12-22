if (typeof host !== "undefined" && host.webSocket) {
    const sockets = new Map();
    globalThis.WebSocket = function WebSocket(url, protocols) {
        if (protocols !== undefined) throw "WebSocket subprotocols are unsupported";
        const socket = this;
        const listeners = new Map();
        socket.url = String(url);
        socket.readyState = 0;
        const id = host.webSocket("open", socket.url);
        if (id?.error) throw id.error;
        socket.id = id;
        function emit(type, data) {
            if (!sockets.has(id)) return;
            if (type === "open") socket.readyState = 1;
            if (type === "close") {
                socket.readyState = 3;
                sockets.delete(id);
            }
            const event = { ...data, type, target: socket };
            const name = "on" + type;
            if (typeof socket[name] === "function") socket[name](event);
            for (const handler of listeners.get(type) ?? []) handler(event);
        }
        sockets.set(id, emit);
        socket.addEventListener = function (type, handler) {
            if (typeof handler !== "function") return;
            if (!listeners.has(type)) listeners.set(type, new Set());
            listeners.get(type).add(handler);
        };
        socket.removeEventListener = (type, handler) => listeners.get(type)?.delete(handler);
        socket.send = function (text) {
            if (socket.readyState !== 1) throw "WebSocket is not open";
            if (typeof text !== "string") throw "WebSocket requires a text message";
            const result = host.webSocket("send", id, text);
            if (result?.error) throw result.error;
        };
        socket.close = function () {
            if (socket.readyState >= 2) return false;
            socket.readyState = 2;
            const closed = host.webSocket("close", id);
            emit("close", { code: closed ? 1000 : 1006 });
            return closed;
        };
    };
    WebSocket.CONNECTING = 0;
    WebSocket.OPEN = 1;
    WebSocket.CLOSING = 2;
    WebSocket.CLOSED = 3;
    equicord.localSocket.connectWs = function (url, callbacks = {}) {
        const socket = new WebSocket(url);
        socket.onopen = () => callbacks.onOpen?.();
        socket.onmessage = event => callbacks.onMessage?.(event.data);
        socket.onerror = event => callbacks.onError?.(event.message);
        socket.onclose = event => callbacks.onClose?.(event.code);
        return {
            id: socket.id,
            send(payload) { socket.send(typeof payload === "string" ? payload : JSON.stringify(payload)); },
            close() { socket.onclose = undefined; return socket.close(); }
        };
    };
    subscribe("gateway", "equicord:local-ws", data => {
        const emit = sockets.get(data.id);
        if (emit) emit(data.kind, data.payload);
    });
}

if (typeof host !== "undefined" && host.surface) {
    const providers = new Map();
    const events = ["onMouseDownCapture", "onMouseOverCapture", "onMouseOutCapture", "onFocusCapture", "onBlurCapture", "onMouseMoveCapture", "onMouseEnterCapture", "onMouseLeaveCapture"];
    function publishSurface(id, entry) {
        const props = entry.provider() ?? {};
        const out = { observeEvents: 0 };
        for (const key of Object.keys(props)) {
            if (key === "style" || key.startsWith("data-")) out[key] = props[key];
            const index = events.findIndex(name => name === key);
            if (index >= 0 && typeof props[key] === "function") out.observeEvents |= 1 << index;
        }
        host.surface("publish", entry.surface, id, out);
        entry.props = props;
    }
    equicord.SurfaceClasses.addSurfacePropsProvider = function (surface, provider) {
        let id = 1;
        while (providers.has(id)) id++;
        if (id > 256) throw "too many surface providers";
        const entry = { surface, provider };
        publishSurface(id, entry);
        providers.set(id, entry);
        return () => {
            if (providers.get(id) !== entry) return;
            host.surface("remove", surface, id, null);
            providers.delete(id);
        };
    };
    equicord.SurfaceClasses.notifySurfaceClassesChanged = function (surface) {
        for (const [id, entry] of providers) {
            if (!surface || surface === entry.surface) publishSurface(id, entry);
        }
    };
    subscribe("gatewayBefore", "equicord:surface-refresh", data => equicord.SurfaceClasses.notifySurfaceClassesChanged(data.surface));
    subscribe("gatewayBefore", "equicord:surface-pointer", data => {
        const entry = providers.get(data.provider);
        const handler = entry?.props[data.property];
        if (typeof handler !== "function") return;
        let flags = data.flags;
        handler({ ...data, preventDefault() { flags |= 1; }, stopPropagation() { flags |= 2; } });
        return flags;
    });
}

if (typeof host !== "undefined" && host.audio) {
    const players = new Map();
    equicord.audio.createAudioPlayer = function (source, options = {}) {
        const audio = String(source).replace("https://github.com/Equicord/Equibored/raw/main/sounds/", "https://raw.githubusercontent.com/Equicord/Equibored/main/sounds/");
        let id = 1;
        while (players.has(id)) id++;
        if (id > 512) throw "too many audio players";
        const entry = { options, loaded: false };
        players.set(id, entry);
        function send(action) {
            if (players.get(id) !== entry) return;
            if (!entry.loaded && action !== "delete") {
                host.audio("load", id, { audio, volume: options.volume ?? 100, speed: options.speed ?? 1 });
                entry.loaded = true;
            }
            if (action !== "load" && entry.loaded) host.audio(action, id, null);
            if (action === "delete") players.delete(id);
        }
        if (options.preload) send("load");
        return {
            play() { send("play"); },
            restart() { send("restart"); },
            pause() { send("pause"); },
            stop() { send("stop"); },
            delete() { send("delete"); }
        };
    };
    subscribe("gateway", "equicord:audio-event", data => {
        const player = players.get(data.id);
        if (!player) return;
        if (data.kind === "ended") player.options.onEnded?.();
        if (data.kind === "error") player.options.onError?.(data.data);
    });
}

if (typeof host !== "undefined" && host.image) {
    function imageFrame(image) {
        return { width: image.width, height: image.height, data: image.data.toBase64(), delay: image.delay ?? 0 };
    }
    function imageJob(op, items, width = 0, height = 0) {
        const result = host.image(op, items, width, height);
        if (result.error) throw result.error;
        if (typeof result === "string") return Uint8Array.fromBase64(result);
        for (const frame of result) frame.data = Uint8Array.fromBase64(frame.data);
        return result;
    }
    equicord.images = Object.freeze({
        async decode(bytes) { return imageJob("decode", [bytes.toBase64()]); },
        async text(width, text, options = {}) {
            const { font = "sans-serif", size = 16, padding = 0, color = 255, background = 0 } = options;
            return imageJob("text", [{ text, font, size, padding, color, background }], width)[0];
        },
        async canvas(width, height, layers = []) {
            return imageJob("canvas", layers.map(layer => ({
                image: imageFrame(layer.image), x: layer.x, y: layer.y, width: layer.width, height: layer.height,
                rotate: layer.rotate ?? 0, flipX: layer.flipX, flipY: layer.flipY
            })), width, height)[0];
        },
        async encodePng(image) { return imageJob("png", [imageFrame(image)]); },
        async encodeGif(frames) { return imageJob("gif", frames.map(imageFrame), frames[0]?.width, frames[0]?.height); }
    });
}
