import { playAudio } from "@api/AudioPlayer";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, MessageStore, PresenceStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin, { OptionType } from "@utils/types";

const SAMPLE_RATE = 16000;
const NOTE_SECONDS = 0.2;
const NOTE_GAP = 0.12;
const COOLDOWN_MS = 1500;
const MAX_RULES = 200;

const TONES: Record<string, number[]> = { Soft: [440, 554], Glass: [660, 880], Low: [260, 330] };

type Scope = "user" | "channel" | "server";
interface Rule { owner: string; scope: Scope; id: string; tone: string; }

let last = 0;
let panel: Equicord.CustomModalHandle | undefined;

const settings = definePluginSettings({
    rules: { type: OptionType.CUSTOM, description: "Chime rules", default: [] as Rule[], hidden: true },
    volume: { type: OptionType.SLIDER, description: "Additional chime volume.", markers: [0, 10, 20, 40], default: 10 },
    onlyUnfocused: { type: OptionType.BOOLEAN, description: "Play chimes only when Discord is not focused.", default: true },
    list: {
        type: OptionType.COMPONENT,
        description: "Chimes you picked.",
        render: renderRules,
        onAction: act,
    },
});

function act(action: string) {
    const [kind, scope, id] = action.split(":");
    if (kind === "preview") play(scope);
    else setRule(scope as Scope, id);
}

function chime(notes: number[]) {
    const count = Math.ceil(SAMPLE_RATE * (NOTE_GAP * (notes.length - 1) + NOTE_SECONDS));
    const bytes = new Uint8Array(44 + count * 2);
    const view = new DataView(bytes.buffer);
    const tag = (at: number, text: string) => [...text].forEach((c, i) => { bytes[at + i] = c.charCodeAt(0); });
    tag(0, "RIFF");
    view.setUint32(4, 36 + count * 2, true);
    tag(8, "WAVEfmt ");
    view.setUint32(16, 16, true);
    view.setUint16(20, 1, true);
    view.setUint16(22, 1, true);
    view.setUint32(24, SAMPLE_RATE, true);
    view.setUint32(28, SAMPLE_RATE * 2, true);
    view.setUint16(32, 2, true);
    view.setUint16(34, 16, true);
    tag(36, "data");
    view.setUint32(40, count * 2, true);
    for (let i = 0; i < count; i++) {
        const sample = notes.reduce((sum, hz, note) => {
            const t = i / SAMPLE_RATE - note * NOTE_GAP;
            return t < 0 || t > NOTE_SECONDS ? sum : sum + Math.sin(2 * Math.PI * hz * t) * Math.min(1, t / 0.02) * (1 - t / NOTE_SECONDS) ** 2;
        }, 0);
        view.setInt16(44 + i * 2, Math.round(sample * 0.2 * 32767), true);
    }
    let binary = "";
    for (let i = 0; i < bytes.length; i += 4096) binary += String.fromCharCode(...bytes.subarray(i, i + 4096));
    return `data:audio/wav;base64,${btoa(binary)}`;
}

function play(tone: string) {
    const { volume } = settings.store;
    if (volume > 0) playAudio(chime(TONES[tone]), { volume });
}

function setRule(scope: Scope, id: string, tone?: string) {
    const owner = UserStore.getCurrentUser()!.id;
    const rules = settings.store.rules.filter(rule => rule.owner !== owner || rule.scope !== scope || rule.id !== id);
    if (tone && rules.length < MAX_RULES) rules.push({ owner, scope, id, tone });
    settings.store.rules = rules;
    equicord.refreshSettingsTab();
}

const ownRules = () => settings.store.rules.filter(({ owner }) => owner === UserStore.getCurrentUser()?.id);

function nameOf({ scope, id }: Rule) {
    if (scope === "user") return UserStore.getUser(id)?.username ?? id;
    return (scope === "server" ? GuildStore.getGuild(id) : ChannelStore.getChannel(id))?.name || id;
}

function renderRules(): Equicord.UiNode {
    return {
        type: "stack",
        gap: 8,
        children: [
            { type: "text", text: "Right click a person, channel or server to give it a chime. It plays on top of Discord's own notification sound.", color: "muted" },
            { type: "row", gap: 8, children: Object.keys(TONES).map(tone => ({ type: "button", id: `chime-${tone}`, label: tone, action: `preview:${tone}` })) },
            ...ownRules().map((rule): Equicord.UiNode => ({
                type: "row",
                gap: 8,
                align: "center",
                children: [
                    { type: "text", text: `${nameOf(rule)}: ${rule.tone}`, flexGrow: 1 },
                    { type: "button", id: `chime-remove-${rule.scope}-${rule.id}`, label: "Remove", variant: "danger_secondary", action: `remove:${rule.scope}:${rule.id}` },
                ],
            })),
        ],
    };
}

const menu = (scope: Scope, key: "userId" | "channelId" | "guildId"): Equicord.NavContextMenuPatchCallback => (children, context) => {
    const id = context[key];
    if (!id) return;
    const current = ownRules().find(rule => rule.scope === scope && rule.id === id)?.tone;
    children.push({
        id: `db-chime-${scope}`,
        label: "Notification chime",
        children: [
            ...Object.keys(TONES).map(tone => ({
                id: `db-chime-${scope}-${tone}`,
                label: tone,
                radio: true,
                checked: current === tone,
                onClick() {
                    setRule(scope, id, tone);
                    play(tone);
                },
            })),
            { id: `db-chime-${scope}-none`, label: "Remove custom chime", onClick: () => setRule(scope, id) },
        ],
    });
};

definePlugin({
    name: "NotificationSoundsPlus",
    description: "Assign optional local notification chimes to users, channels and servers.",
    authors: [DeadboltDevs.Zot],
    tags: ["Notifications"],
    settings,

    toolboxActions: {
        "Notification chimes"() {
            panel?.close();
            panel = openModal({
                title: "Notification sounds plus",
                body: renderRules(),
                onAction(action) {
                    act(action);
                    panel?.update({ body: renderRules() });
                },
            });
        },
    },

    stop() {
        panel?.close();
        panel = undefined;
    },

    contextMenus: {
        "user-context": menu("user", "userId"),
        "channel-context": menu("channel", "channelId"),
        "thread-context": menu("channel", "channelId"),
        "gdm-context": menu("channel", "channelId"),
        "guild-context": menu("server", "guildId"),
    },

    gateway: {
        "equicord:notification"({ channelId, messageId, focused }: Equicord.MessageNotification) {
            if (Date.now() - last < COOLDOWN_MS || (focused && settings.store.onlyUnfocused) || PresenceStore.getStatus().status === "dnd") return;
            const authorId = MessageStore.getMessage(channelId, messageId)?.author?.id;
            const guildId = ChannelStore.getChannel(channelId)?.guild_id;
            const rules = ownRules();
            const rule = rules.find(({ scope, id }) => scope === "user" && id === authorId)
                ?? rules.find(({ scope, id }) => scope === "channel" && id === channelId)
                ?? rules.find(({ scope, id }) => scope === "server" && id === guildId);
            if (!rule) return;
            last = Date.now();
            play(rule.tone);
        },
    },
});
