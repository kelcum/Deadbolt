if (!globalThis.equicord) globalThis.equicord = {};
equicord.definePlugin = definePlugin;
const eventWildcards = { "equicord:out:": "equicord:out:*", "equicord:": null };

function declareMethods(namespace, methods) {
    let api = equicord;
    for (const key of namespace.split(".")) {
        if (!api[key]) api[key] = {};
        api = api[key];
    }
    if (typeof host !== "undefined") {
        if (namespace === "storage" && host.readStorage && host.writeStorage) return;
        if (namespace === "dataStore" && host.readDataStore && host.writeDataStore) return;
    }
    if (!methods) return;
    for (const name of methods.split(" ")) {
        if (!api[name]) api[name] = function () {
            throw "equicord." + namespace + "." + name + " is not granted";
        };
    }
}

declareMethods("native");
declareMethods("stores", "me status user guild guilds channel channels cachedDmSummaries unreadChannels activeChannelId windowFocused relationship friends blocked voiceState voiceChannelUsers presence messages message frecency loadFrecency profile");
declareMethods("composer");
declareMethods("commands.uploads");
declareMethods("settings");
declareMethods("images", "decode canvas encodePng encodeGif");
declareMethods("audio", "soundpacks addAudioProcessor createAudioPlayer defaultAudioNames identifyAudioType playAudio removeAudioProcessor");
declareMethods("badges", "addProfileBadge get list removeProfileBadge");
declareMethods("commands", "generateId list register sendBotMessage unregister");
declareMethods("dataStore", "clear createStore del delMany entries get getMany keys set setMany update values");
declareMethods("files", "pickFiles pickJson saveBytes saveJson zipSync");
declareMethods("gateway", "beforeSend dispatch onSend send");
declareMethods("localSocket", "connectWs sendUdp");
declareMethods("memberListDecorators", "addMemberListDecorator refresh removeMemberListDecorator");
declareMethods("messages", "updateMessage");
declareMethods("notices", "current dismiss list pop show");
declareMethods("notifications", "clear delete getLog openLog show");
declareMethods("storage", "delete get set");
declareMethods("styles", "deleteTheme getQuickCss list listThemes onThemeChange readTheme setQuickCss writeTheme");
declareMethods("SurfaceClasses", "addSurfacePropsProvider getSurfaceData isAvailable notifySurfaceClassesChanged");
declareMethods("ui", "counts list setHidden");
declareMethods("ui.chatBox", "add list openMenu remove update");
declareMethods("ui.contextMenus", "add addGlobalPatch addPatch list remove removeGlobalPatch removePatch update");
declareMethods("ui.expressionPicker", "add list openMenu remove update");
declareMethods("ui.gifPicker", "add list openMenu remove update");
declareMethods("ui.headerBar", "addChannelToolbarButton addHeaderBarButton list openMenu remove update");
declareMethods("ui.memberList", "add list openMenu remove update");
declareMethods("ui.messageAccessories", "add addMessageAccessory list openMenu remove removeMessageAccessory update");
declareMethods("ui.messageDecorations", "list openMenu update addMessageDecoration removeMessageDecoration");
declareMethods("ui.messagePopover", "add list openMenu remove update addMessagePopoverButton removeMessagePopoverButton");
declareMethods("ui.modals", "alert confirm open");
declareMethods("ui.overlay", "viewport draw");
declareMethods("PluginManager", "isPluginEnabled isPluginRequired startPlugin stopPlugin");
declareMethods("ui.profileSections", "addProfileSection list openMenu removeProfileSection update");
declareMethods("ui.serverList", "add list openMenu remove update");
declareMethods("ui.userArea", "add list openMenu remove update");
declareMethods("users", "get");
declareMethods("userSettings", "definitions getSetting updateSetting get getAll getProto onChange update");

const savedKeys = Object.keys(pluginSettings.current);

if (!equicord.log) {
    const log = {};
    for (const level of ["info", "warn", "error"]) {
        log[level] = function (...args) {
            if (typeof host === "undefined" || !host.log) throw "logging is not granted";
            const message = args.map(item => {
                if (typeof item === "string") return item;
                if (item instanceof Error) return item.message;
                return JSON.stringify(item) ?? String(item);
            }).join(" ");
            host.log(level, message);
        };
    }
    equicord.log = Object.freeze(log);
}

const extraHooks = { gateway: {}, gatewayBefore: {} };
function subscribe(group, event, handler) {
    if (typeof event !== "string" || !event || typeof handler !== "function") throw "invalid gateway listener";
    const hooks = extraHooks[group];
    if (!hooks[event]) {
        const listeners = new Set();
        hooks[event] = async function (data, name) {
            let changed = false;
            for (const entry of listeners) {
                const value = await entry.handler(data, name);
                if (group !== "gatewayBefore" || value === undefined) continue;
                if (value === false) return false;
                data = value;
                changed = true;
            }
            if (changed) return data;
        };
        hooks[event].listeners = listeners;
    }
    const listeners = hooks[event].listeners;
    const entry = { handler };
    listeners.add(entry);
    return () => {
        if (listeners.delete(entry) && !listeners.size) hooks[event] = undefined;
    };
}
if (!equicord.gateway.on) equicord.gateway.on = (event, handler) => subscribe("gateway", event, handler);
if (!equicord.gateway.before) equicord.gateway.before = (event, handler) => subscribe("gatewayBefore", event, handler);

function styleAction(action, id, css) {
    if (typeof host === "undefined" || typeof host.styleOp !== "function") throw "style access is not granted";
    const payload = { id: String(id) };
    if (action === "register") payload.css = String(css ?? "");
    if (action === "setEnabled") payload.enabled = Boolean(css);
    const reply = JSON.parse(host.styleOp(action, JSON.stringify(payload)));
    if (reply.error !== undefined) throw new Error(reply.error);
    return Boolean(reply.ok);
}

if (!equicord.styles.setEnabled) equicord.styles.setEnabled = function (id, enabled) {
    return styleAction("setEnabled", id, enabled);
};
if (!equicord.styles.unregister) equicord.styles.unregister = function (id) {
    return styleAction("unregister", id);
};
if (!equicord.styles.register) equicord.styles.register = function (id, css) {
    styleAction("register", id, css);
    return () => equicord.styles.unregister(id);
};

if (!equicord.commands.findOption) equicord.commands.findOption = function (args, key, fallback) {
    for (const item of args) if (item.name === key) return item.value ?? fallback;
    return fallback;
};

if (!equicord.commands.prepareOption) equicord.commands.prepareOption = function (option) {
    option.displayName ||= option.name;
    option.displayDescription ||= option.description;
    for (const child of option.options ?? []) {
        for (const choice of child.choices ?? []) choice.displayName ||= choice.name;
        equicord.commands.prepareOption(child);
    }
    return option;
};

function readStorage() {
    const raw = host.readStorage();
    if (raw) {
        try {
            const data = JSON.parse(raw);
            if (data && typeof data === "object" && !Array.isArray(data)) return data;
        } catch {}
    }
    return {};
}

if (typeof host !== "undefined" && host.readStorage && host.writeStorage) {
    const storage = equicord.storage;
    if (!storage.get) storage.get = function (key, fallback) {
        const value = readStorage()[key];
        return value === undefined ? fallback : value;
    };
    if (!storage.set) storage.set = function (key, value) {
        const data = readStorage();
        data[key] = value;
        host.writeStorage(JSON.stringify(data));
    };
    if (!storage.delete) storage.delete = function (key) {
        const data = readStorage();
        data[key] = undefined;
        host.writeStorage(JSON.stringify(data));
    };
}

if (typeof host !== "undefined" && host.readDataStore && host.writeDataStore) {
    function makeStore(name) {
        function keyOf(key) {
            if (typeof key !== "string" && !Number.isFinite(key)) throw "expected a string or number key";
            return JSON.stringify(key);
        }
        function read() {
            return JSON.parse(host.readDataStore())[name] ?? {};
        }
        function write(changes, removed) {
            const data = JSON.parse(host.readDataStore());
            const store = data[name] ?? {};
            for (const [key, value] of changes) store[keyOf(key)] = value;
            for (const key of removed) store[keyOf(key)] = undefined;
            data[name] = store;
            host.writeDataStore(JSON.stringify(data));
        }
        return Object.freeze({
            async get(key) { return read()[keyOf(key)]; },
            async getMany(keys) {
                const store = read();
                return keys.map(key => store[keyOf(key)]);
            },
            async set(key, value) { write([[key, value]], []); },
            async setMany(entries) { write(entries, []); },
            async update(key, fn) {
                let value = fn(read()[keyOf(key)]);
                if (typeof value?.then === "function") value = await value;
                write([[key, value]], []);
            },
            async del(key) { write([], [key]); },
            async delMany(keys) { write([], keys); },
            async clear() {
                const data = JSON.parse(host.readDataStore());
                data[name] = undefined;
                host.writeDataStore(JSON.stringify(data));
            },
            async keys() { return Object.keys(read()).map(key => JSON.parse(key)); },
            async values() { return Object.values(read()); },
            async entries() {
                const store = read();
                return Object.keys(store).map(key => [JSON.parse(key), store[key]]);
            }
        });
    }
    const api = equicord.dataStore;
    const store = makeStore("default");
    if (!api.createStore) api.createStore = function (db, name) {
        return makeStore(JSON.stringify([String(db), String(name)]));
    };
    for (const method of Object.keys(store)) {
        if (api[method]) continue;
        const arity = ({ get: 1, getMany: 1, set: 2, setMany: 1, update: 2, del: 1, delMany: 1 })[method] ?? 0;
        api[method] = function (...args) {
            return (args[arity] ?? store)[method](...args);
        };
    }
}

equicord.migratePluginSettings = function (name, ...previous) {
    if (savedKeys.length) return;
    for (const old of previous) {
        const source = pluginSettings.legacy[old];
        if (source && Object.keys(source).length) {
            for (const key of Object.keys(source)) pluginSettings.current[key] = source[key];
            return;
        }
    }
};

equicord.migratePluginSetting = function (name, key, previous) {
    const store = pluginSettings.current;
    if (store[previous] !== undefined && !savedKeys.includes(key)) {
        store[key] = store[previous];
        store[previous] = undefined;
    }
};

equicord.migrateSettingsFromPlugin = function (name, previous, ...keys) {
    const source = pluginSettings.legacy[previous];
    if (!source) return;
    for (const key of keys) {
        if (!savedKeys.includes(key) && source[key] !== undefined) pluginSettings.current[key] = source[key];
    }
};

equicord.migrateSettingFromStorage = function (key, previous, validate) {
    if (savedKeys.includes(key) || typeof host === "undefined" || typeof host.readStorage !== "function") return;
    const value = readStorage()[previous];
    if (value !== undefined && (!validate || validate(value))) pluginSettings.current[key] = value;
};
equicord.OptionType = Object.freeze({
    STRING: "string", NUMBER: "number", BIGINT: "bigint", BOOLEAN: "boolean",
    SELECT: "select", SLIDER: "slider", CUSTOM: "custom", COMPONENT: "component"
});

equicord.definePluginSettings = function (def) {
    const store = pluginSettings.current;
    const keys = Object.keys(def);
    for (let i = 0; i < keys.length; i++) {
        const key = keys[i];
        const option = def[key];
        let value = option.default;
        if (value === undefined && option.type === "select") {
            const choices = option.options;
            value = choices[0].value;
            for (let j = 0; j < choices.length; j++) {
                if (choices[j].default) value = choices[j].value;
            }
        }
        if (value === undefined) {
            value = ({ string: "", number: 0, boolean: false, slider: 0, bigint: "0" })[option.type] ?? null;
        }
        if (store[key] === undefined) store[key] = value;
    }
    return { def, store, plain: store, withPrivateSettings() { return this; } };
};

equicord.commands.ApplicationCommandType = Object.freeze({
    CHAT_INPUT: 1, USER: 2, MESSAGE: 3, PRIMARY_ENTRY_POINT: 4
});
equicord.commands.ApplicationCommandInputType = Object.freeze({
    BUILT_IN: 0, BUILT_IN_TEXT: 1, BUILT_IN_INTEGRATION: 2, BOT: 3, PLACEHOLDER: 4
});
equicord.commands.ApplicationCommandOptionType = Object.freeze({
    SUB_COMMAND: 1, SUB_COMMAND_GROUP: 2, STRING: 3, INTEGER: 4, BOOLEAN: 5, USER: 6,
    CHANNEL: 7, ROLE: 8, MENTIONABLE: 9, NUMBER: 10, ATTACHMENT: 11
});
equicord.badges.BadgePosition = Object.freeze({ START: 0, END: 1 });
equicord.badges.BadgeRarity = Object.freeze({ COMMON: 1, RARE: 2, EPIC: 3, MYTHIC: 5 });
