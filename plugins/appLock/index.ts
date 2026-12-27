import { addHeaderBarButton } from "@api/HeaderBar";
import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const ID = "AppLock";

const settings = definePluginSettings({
    showButton: { type: OptionType.BOOLEAN, description: "Show a lock button in the top bar.", default: true, onChange: () => refreshButton() },
    lockOnStartup: { type: OptionType.BOOLEAN, description: "Ask for your password whenever Discord opens or reloads.", default: true },
});

let locked = false;
let typed = "";
let attempts = 0;
let retryAt = 0;
let removeButton: (() => void) | undefined;
let retry: ReturnType<typeof setTimeout> | undefined;
let modal: Equicord.CustomModalHandle | undefined;
let fields = { current: "", password: "", confirm: "" };

function refreshButton() {
    removeButton?.();
    removeButton = settings.store.showButton
        ? addHeaderBarButton("app-lock", () => ({ icon: "icons/Lock.svg", tooltip: "Lock Discord", onClick: () => manualLock() }))
        : undefined;
}

function cover(status: string) {
    return equicord.native.setScreenCover?.(ID, [
        "Deadbolt",
        "Enter your AppLock password to continue.",
        typed ? "•".repeat(Math.min(typed.length, 32)) : "Type it and press Enter.",
        status,
        "Forgot your password? Close Discord, delete this file, then open Discord again:",
        equicord.native.appLockStatus?.().path ?? "",
    ]) === true;
}

function lock() {
    typed = "";
    locked = cover("");
    if (locked) modal?.close();
    return locked;
}

function manualLock() {
    if (locked) return;
    const status = equicord.native.appLockStatus?.();
    if (status && !status.configured) showToast?.("Set a password in AppLock settings first.", "critical");
    else if (!lock()) showToast?.("AppLock is unavailable on this client.", "critical");
}

function lockAtStart(tries: number) {
    if (lock()) return;
    if (tries > 0) retry = setTimeout(() => lockAtStart(tries - 1), 500);
    else showToast?.("AppLock is unavailable on this client.", "critical");
}

function submit() {
    if (Date.now() < retryAt) return cover("Wait a few seconds before trying again.");
    const valid = equicord.native.appLockCheck?.(typed);
    typed = "";
    if (valid) {
        locked = false;
        attempts = 0;
        return equicord.native.setScreenCover?.(ID, null);
    }
    attempts++;
    retryAt = Date.now() + Math.min(30_000, 1000 * 2 ** Math.min(attempts - 1, 5));
    cover("Incorrect password. Try again shortly.");
}

function keydown(event: Equicord.KeyEvent) {
    if (!locked || event.alt && event.key === "f4") return;
    if (event.key === "enter") {
        if (!event.repeat && typed) submit();
        return false;
    }
    if (event.key === "backspace") typed = typed.slice(0, -1);
    else if (event.key === "escape") typed = "";
    else if (event.keyChar?.length === 1 && !event.meta && (!event.ctrl || event.alt) && typed.length < 128) typed += event.keyChar;
    else return false;
    cover("");
    return false;
}

function panel(status: string): Equicord.UiNode {
    const configured = equicord.native.appLockStatus?.().configured;
    const input = (id: keyof typeof fields, placeholder: string): Equicord.UiNode => ({ type: "input", id: `app-lock-${id}`, value: fields[id], placeholder, sensitive: true, action: id });
    return {
        type: "stack",
        gap: 10,
        children: [
            { type: "text", text: configured ? "Change password" : "Set up AppLock", weight: 600 },
            { type: "text", text: "Use a separate password, not your Discord password. This only hides the window. It is not encryption or account security.", color: "muted" },
            ...configured ? [input("current", "Current password")] : [],
            input("password", "New password (8+ characters)"),
            input("confirm", "Confirm password"),
            {
                type: "row",
                gap: 8,
                wrap: true,
                children: [
                    { type: "button", id: "app-lock-save", label: "Save password", size: "small", action: "save" },
                    ...configured ? [
                        { type: "button", id: "app-lock-now", label: "Lock now", size: "small", variant: "secondary", action: "lock" } as const,
                        { type: "button", id: "app-lock-remove", label: "Remove password", size: "small", variant: "danger_secondary", action: "remove" } as const,
                    ] : [],
                ],
            },
            ...status ? [{ type: "text", text: status, color: "muted" } as const] : [],
            { type: "text", text: "Forgot your password? Delete app-lock.json from the Deadbolt folder. Use your device lock for real protection.", color: "muted", size: 12 },
        ],
    };
}

function save(remove: boolean) {
    const { current, password, confirm } = fields;
    if (!remove && (!/^[ -~]{8,128}$/.test(password) || password !== confirm))
        return "Use at least 8 characters and enter matching passwords.";
    if (!equicord.native.appLockSet?.(current, remove ? null : password)) return "Current password is incorrect.";
    fields = { current: "", password: "", confirm: "" };
    return remove ? "Password removed." : "Password saved on this device.";
}

function openSetup() {
    fields = { current: "", password: "", confirm: "" };
    modal = equicord.ui.modals.open({
        title: "AppLock",
        body: panel(""),
        onAction(action, value) {
            if (action === "save" || action === "remove") {
                try {
                    modal?.update({ body: panel(save(action === "remove")) });
                } catch {
                    modal?.update({ body: panel("Could not save the local password.") });
                }
            } else if (action === "lock") manualLock();
            else fields[action as keyof typeof fields] = value ?? "";
        },
    });
}

definePlugin({
    name: ID,
    description: "Lock Discord with a separate password. It hides the window content and is not encryption.",
    authors: [DeadboltDevs.Zot],
    tags: ["Privacy", "Utility"],
    settings,

    toolboxActions: { "Lock Discord": manualLock },
    settingsAboutComponent: () => ({ type: "button", id: "app-lock-setup", label: "Password and lock", size: "small", action: "setup" }),
    onAboutAction: openSetup,
    gatewayBefore: { "equicord:keydown": keydown },

    start() {
        refreshButton();
        if (settings.store.lockOnStartup && equicord.native.appLockStatus?.().configured) lockAtStart(20);
    },

    stop() {
        clearTimeout(retry);
        removeButton?.();
        modal?.close();
        locked = false;
        typed = "";
        equicord.native.setScreenCover?.(ID, null);
    },
});
