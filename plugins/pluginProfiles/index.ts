import * as DataStore from "@api/DataStore";
import { isPluginEnabled, plugins, startPlugin, stopPlugin } from "@api/PluginManager";
import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { confirmAction, openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

const OLD_KEY = "PluginProfiles_profiles";
const PREVIOUS = "Before last switch";
const MAX_PROFILES = 16;
const PROTECTED = ["PluginProfiles", "DeadboltDoctor", "CrashHandler"];

interface Profile {
    name: string;
    enabled: string[];
    known: string[];
}

const selectable = () => Object.values(plugins).filter(({ name, required }) => !required && !PROTECTED.includes(name)).map(({ name }) => name);
const key = () => `zot:PluginProfiles:${UserStore.getCurrentUser()?.id}`;
const load = async () => (await DataStore.get<Profile[]>(key())) ?? (await DataStore.get<Profile[]>(OLD_KEY)) ?? [];
const capture = (name: string): Profile => {
    const known = selectable();
    return { name, enabled: known.filter(isPluginEnabled), known };
};

function changesOf({ enabled, known }: Profile) {
    const differing = selectable().filter(name => known.includes(name) && enabled.includes(name) !== isPluginEnabled(name));
    return { enable: differing.filter(name => enabled.includes(name)), disable: differing.filter(name => !enabled.includes(name)) };
}

async function store(profile: Profile) {
    const others = (await load()).filter(({ name }) => name !== profile.name);
    if (profile.name !== PREVIOUS && others.length >= MAX_PROFILES) return false;
    await DataStore.set(key(), [profile, ...others]);
    return true;
}

async function apply(profile: Profile) {
    const { enable, disable } = changesOf(profile);
    await store(capture(PREVIOUS));
    disable.forEach(name => stopPlugin(name));
    enable.forEach(name => startPlugin(name));
    showToast?.(`Switched to ${profile.name}.`, "success");
}

function confirmApply(profile: Profile) {
    const { enable, disable } = changesOf(profile);
    if (!enable.length && !disable.length) {
        showToast?.("Already matches this profile.");
        return;
    }
    confirmAction({
        title: `Switch to ${profile.name}?`,
        body: `Turns on: ${enable.join(", ") || "nothing"}. Turns off: ${disable.join(", ") || "nothing"}. Your current set is kept as "${PREVIOUS}".`,
        confirmText: "Switch",
        onConfirm() {
            apply(profile);
        },
    });
}

async function openProfiles() {
    let profiles = await load();
    let name = "";
    let shown = "";
    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 12,
        children: [
            {
                type: "row",
                gap: 8,
                children: [
                    { type: "input", id: "profile-name", value: name, placeholder: "Gaming, streaming, work", action: "name" },
                    { type: "button", id: "profile-save", label: "Save current set", action: "save" },
                ],
            },
            {
                type: "scroll",
                maxHeight: 380,
                gap: 8,
                children: profiles.length ? profiles.map((profile, i) => ({
                    type: "row",
                    gap: 8,
                    align: "center",
                    children: [
                        { type: "text", text: `${profile.name}, ${profile.enabled.length} on`, flexGrow: 1 },
                        { type: "button", id: `profile-preview-${i}`, label: "Preview changes", variant: shown === profile.name ? "primary" : "secondary", action: `preview:${i}` },
                        { type: "button", id: `profile-use-${i}`, label: "Switch", action: `use:${i}` },
                        { type: "button", id: `profile-remove-${i}`, label: "Remove", variant: "danger_secondary", action: `remove:${i}` },
                    ],
                })) : [{ type: "text", text: "No profiles yet. Name the plugins you have on now and save them.", color: "muted" }],
            },
            ...profiles.filter(profile => profile.name === shown).map((profile): Equicord.UiNode => {
                const { enable, disable } = changesOf(profile);
                return {
                    type: "card",
                    gap: 8,
                    children: [
                        { type: "text", text: `${profile.name}: ${enable.length} enable, ${disable.length} disable`, weight: 600 },
                        { type: "text", text: `Enable: ${enable.join(", ") || "None"}`, size: 12 },
                        { type: "text", text: `Disable: ${disable.join(", ") || "None"}`, size: 12 },
                    ],
                };
            }),
        ],
    });
    const modal = openModal({
        title: "Plugin profiles",
        size: "md",
        body: body(),
        footer: [{ label: "Close", action: "close", variant: "primary" }],
        async onAction(action, value) {
            const [kind, index] = action.split(":");
            if (kind === "name") {
                name = value ?? "";
                modal.update({ body: body() });
                return;
            }
            if (kind === "preview") {
                shown = profiles[Number(index)].name;
                modal.update({ body: body() });
                return;
            }
            if (kind === "close" || kind === "use") {
                modal.close();
                if (kind === "use") confirmApply(profiles[Number(index)]);
                return;
            }
            if (kind === "save") {
                const title = name.trim().slice(0, 40);
                if (!title) {
                    showToast?.("Give the profile a name first.");
                    return;
                }
                if (await store(capture(title))) {
                    name = "";
                    showToast?.("Saved plugin enablement profile.", "success");
                }
                else showToast?.("Remove a profile first, 16 is the most you can keep.", "critical");
            } else {
                await DataStore.set(key(), profiles.filter((_, i) => i !== Number(index)));
            }
            profiles = await load();
            modal.update({ body: body() });
        },
    });
}

definePlugin({
    name: "PluginProfiles",
    description: "Save sets of enabled plugins and switch between them. The set you had before is always kept.",
    authors: [DeadboltDevs.Zot],
    tags: ["Utility", "Organisation"],

    toolboxActions: {
        "Plugin profiles": () => { openProfiles(); },
    },
});
