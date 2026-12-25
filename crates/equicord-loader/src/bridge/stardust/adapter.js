const raw = host;
const stardustDefine = definePlugin;
const manifest = pluginSettings.current;
const toB64 = bytes => (bytes instanceof Uint8Array
    ? bytes
    : new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength)).toBase64();
const invoke = (name, ...args) => {
    const fn = raw[name];
    if (typeof fn !== "function") throw new Error(`${name} is not granted`);
    return fn(...args);
};
const encodeImageArgs = (op, args) => {
    if (op === "decode") return [toB64(args[0])];
    if (op === "text") return [args[0]];
    if (op === "png") return [{ width: args[0].width, height: args[0].height, data: toB64(args[0].data) }];
    if (op === "gif") return args.map(f => ({ width: f.width, height: f.height, delay: f.delay, data: toB64(f.data) }));
    if (op === "canvas") {
        return args.map(l => ({
            ...l,
            image: { width: l.image.width, height: l.image.height, data: toB64(l.image.data) },
        }));
    }
    return args;
};
const hostApi = {};
for (const name of [
    "audioNames", "audioOp", "audioType", "badgeOp", "callNative", "clearTimer",
    "cloudRequest", "dataStoreOp", "defineSettings", "dispatchLocal", "extensionOp",
    "fetch", "frecencyOp", "gatewayOpName", "generateId", "getSetting", "getUser",
    "iconNames", "listCommands", "localSocketOp", "log", "memberDecoratorOp",
    "modalOp", "natives", "noticeOp", "notificationOp", "overlay", "pickFile",
    "pickFiles", "pluginInfo", "publishSurfaceProps", "readStorage", "readUpload",
    "registerCommand", "removeSurfaceProvider", "request", "requestId",
    "requestSurfaceRefresh", "restartTimer", "saveFile", "sendBotMessage",
    "sendGateway", "setSetting", "setTimer", "settingsOp", "settingsTab",
    "soundpackMap", "soundpacks", "storeQuery", "styleOp", "subscribe",
    "surfaceClassesAvailable", "surfaceData", "syncOp", "takeCommandArgs",
    "unregisterCommand", "unsubscribe", "updateMessage", "userSettingsOp",
    "writeStorage",
]) {
    hostApi[name] = (...args) => invoke(name, ...args);
}
hostApi.saveBytes = (id, defaultName, bytes, openText) =>
    invoke("saveBytes", id, defaultName, toB64(bytes), Boolean(openText));
hostApi.takeUploadChunk = id => Uint8Array.fromBase64(invoke("takeUploadChunk", id) || "");
hostApi.zip = (names, files, level) =>
    Uint8Array.fromBase64(invoke("zip", names, files.map(toB64), level));
hostApi.image = (id, op, args, width, height) => {
    const res = invoke("image", id, op, encodeImageArgs(op, args), width, height);
    if (res && res.error) throw new RangeError(res.error);
};
const bridge = __equicordPrelude(hostApi, manifest);
let pendingBefore = null;
stardustDefine({
    ready: () => bridge.ready(),
    begin: () => bridge.start(),
    stop() { bridge.stop(); },
    before: (event, json) => bridge.before(event, json),
    async startBefore(event, json) {
        const state = { done: false, value: null };
        pendingBefore = state;
        bridge.before(event, json).then(
            value => { state.done = true; state.value = value === undefined ? null : value; },
            () => { state.done = true; state.value = null; },
        );
        await Promise.resolve();
        await Promise.resolve();
        if (state.done) {
            pendingBefore = null;
            return { done: true, value: state.value };
        }
        return { done: false };
    },
    pollBefore() {
        if (!pendingBefore || !pendingBefore.done) return { done: false };
        const value = pendingBefore.value;
        pendingBefore = null;
        return { done: true, value };
    },
    after(event, json) { bridge.after(event, json); },
    timer(id) { bridge.timer(id); },
    settled(id, json) { bridge.settled(id, json); },
    imageDone(id, error, result) {
        if (error) return bridge.imageDone(id, error);
        if (typeof result === "string") return bridge.imageDone(id, undefined, Uint8Array.fromBase64(result));
        if (Array.isArray(result)) {
            return bridge.imageDone(id, undefined, result.map(f => ({
                delay: f.delay,
                width: f.width,
                height: f.height,
                data: Uint8Array.fromBase64(f.data),
            })));
        }
        bridge.imageDone(id, undefined, result);
    },
    settingChanged(key) { bridge.settingChanged(key); },
    settingStates: () => bridge.settingStates(),
    checkSetting: (key, json) => bridge.checkSetting(key, json),
    renderUi: key => bridge.renderUi(key),
    uiAction(key, action, value) { bridge.uiAction(key, action, value === null ? undefined : value); },
    toolboxLabels: () => bridge.toolboxLabels(),
    toolboxClick(label) { bridge.toolboxClick(label); },
    refreshSurface(surface) { bridge.refreshSurface(surface); },
    surfaceFrame(window, elements) { bridge.surfaceFrame(window, elements); },
    surfaceEvent: (provider, property, type, id, data, flags, cancelable) =>
        bridge.surfaceEvent(provider, property, type, id, data, flags, cancelable),
    audioEvent(id, kind, json) { bridge.audioEvent(id, kind, json); },
    localWsEvent(id, kind, json) { bridge.localWsEvent(id, kind, json); },
});
