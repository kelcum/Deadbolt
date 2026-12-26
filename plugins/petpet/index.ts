import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import { attachImage, pickFiles, saveBytes } from "@api/Files";
import { canvas, decode, encodeGif } from "@api/Images";
import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { addChatBarButton } from "@api/ChatButtons";
import { addKeyListener, removeKeyListener, type KeyboardEvent } from "@api/Keyboard";
import { ChannelStore, GuildStore, DraftStore, DraftType, SelectedChannelStore, UserStore } from "@api/Stores";
import { commandImage } from "@utils/commandImage";
import { replaceLastInDraft, showToast } from "@utils/native";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

migratePluginSettings("PetPet", "petpet");

const settings = definePluginSettings({
    resolution: {
        type: OptionType.SELECT,
        description: "GIF size",
        options: [
            { label: "Small · 64 × 64", value: 64 },
            { label: "Standard · 128 × 128", value: 128, default: true },
            { label: "Large · 256 × 256", value: 256 },
        ],
    },
    delay: {
        type: OptionType.SELECT,
        description: "Animation speed",
        options: [
            { label: "Fast · 20 ms per frame", value: 20, default: true },
            { label: "Medium · 50 ms per frame", value: 50 },
            { label: "Slow · 100 ms per frame", value: 100 },
        ],
    },
    useServerAvatar: {
        type: OptionType.BOOLEAN,
        description: "Use the member’s server avatar when available. Turn off to always use their regular Discord avatar.",
        default: true,
    },
});

let hands: Promise<Equicord.ImageFrame[]> | undefined;
let generation = 0;

async function fetchFrame(url: string) {
    if (!url.startsWith("https://")) throw new Error("Use an HTTPS image URL.");
    const response = await fetch(url);
    if (!response.ok) throw new Error("Could not load the image.");
    const [frame] = await decode(await response.bytes());
    if (!frame) throw new Error("No image frame found.");
    return frame;
}

function avatar(id: string, guild?: Record<string, any>) {
    const member = guild?.members?.find((m: any) => (m.user?.id ?? m.user_id) === id);
    const user = UserStore.getUser(id) ?? member?.user;
    const cdn = "https://cdn.discordapp.com/";
    if (member?.avatar) return cdn + "guilds/" + guild?.id + "/users/" + id + "/avatars/" + member.avatar + ".png?size=512";
    if (!user) throw new Error("That user is not cached.");
    if (user.avatar) return cdn + "avatars/" + id + "/" + user.avatar + ".png?size=512";
    const index = Number(user.discriminator) ? Number(user.discriminator) % 5 : Number((BigInt(id) >> 22n) % 6n);
    return cdn + "embed/avatars/" + index + ".png";
}

async function animate(source: Equicord.ImageFrame, size: number, delay: number, token: number, channelId?: string, active = () => true) {
    // The hand sequence used by upstream PetPet. Retry failed downloads on the next invocation.
    hands ??= (async () => {
        const sequence = [];
        for (let i = 0; i < 10; i++) {
            if (generation !== token) break;
            sequence.push(await fetchFrame("https://raw.githubusercontent.com/VenPlugs/petpet/main/frames/pet" + i + ".gif"));
        }
        return sequence;
    })().catch(error => {
        if (token === generation) hands = undefined;
        throw error;
    });
    const frames = await hands;
    if (generation !== token) return;
    const output: Equicord.ImageFrame[] = [];
    for (const [i, hand] of frames.entries()) {
        if (generation !== token) return;
        const depth = Math.min(i, frames.length - i);
        const width = Math.round(size * (0.8 + depth * 0.02));
        const height = Math.round(size * (0.8 - depth * 0.05));
        const frame = await canvas(size, size, [
            { image: source, x: Math.round(size * 0.6 - width / 2), y: Math.round(size * 0.92 - height), width, height },
            { image: hand, x: 0, y: 0, width: size, height: size },
        ]);
        frame.delay = delay;
        output.push(frame);
    }
    const gif = await encodeGif(output);
    if (generation !== token || !active()) return;
    if (channelId && attachImage) {
        try {
            if (await attachImage(channelId, gif)) return;
        } catch (error) {
            if (generation !== token) return;
            showToast?.(String(error), "critical");
        }
    }
    if (generation === token && active()) await saveBytes("petpet.gif", gif);
}

const commandPattern = /^ ?\/petpet(?:\s|$)/i;
let removeOptions: (() => void) | undefined;
let busy = false;

function validateOptions(size: number, delay: number) {
    if (!Number.isInteger(delay) || delay < 20 || delay > 655350) throw new Error("Delay must be 20–655350 ms.");
    if (!Number.isInteger(size) || size < 2 || size > 1295) throw new Error("Resolution must be 2–1295 pixels.");
}

function currentDraft(channel: string) {
    const draft = DraftStore.getDraft(channel, DraftType.ChannelMessage);
    return commandPattern.test(draft) ? draft : undefined;
}

function choose(action: string) {
    const channel = SelectedChannelStore.getChannelId();
    const draft = channel && currentDraft(channel);
    if (!channel || !draft || busy) return;
    if (action === "image") {
        void generate(channel, draft, true);
        return;
    }
    if (action !== "user" && action !== "url") return;
    const suffix = action === "user" ? "user: @" : "url: ";
    const base = draft.replace(/\s+(?:user:\s*@?|url:\s*)$/i, "").trimEnd();
    replaceLastInDraft?.(" " + base.trimStart() + " " + suffix, channel, draft, draft);
}

async function generate(channel: string, draft: string, file = false) {
    if (busy || currentDraft(channel) !== draft) return;
    const token = generation;
    busy = true;
    try {
        const args = draft.replace(commandPattern, "").trim().replace(/(?:^|\s)(user|url|resolution|delay|no-server-pfp):\s+/gi, " $1:").trim();
        let size: number = settings.store.resolution;
        let delay: number = settings.store.delay;
        let useServerAvatar = settings.store.useServerAvatar;
        let user = "", url = "";
        for (const value of args.split(/\s+/).filter(Boolean)) {
            if (/^delay:/i.test(value)) delay = Number(value.slice(6));
            else if (/^resolution:/i.test(value)) size = Number(value.slice(11));
            else if (/^no-server-pfp:(true|false)$/i.test(value)) useServerAvatar = /false$/i.test(value);
            else if (/^(url:)?https:\/\//i.test(value)) url = value.replace(/^url:/i, "");
            else if (/^(user:)?(<@!?\d+>|\d+)$/i.test(value)) user = value.replace(/\D/g, "");
            else if (value === "image:") file = true;
            else throw new Error("Choose a user, paste an HTTPS image URL or select Image.");
        }
        validateOptions(size, delay);
        if ([file, user, url].filter(Boolean).length > 1) throw new Error("Choose one image source.");
        const guildId = ChannelStore.getChannel(channel)?.guild_id;
        const guild = useServerAvatar && guildId ? GuildStore.getGuild(guildId) : undefined;
        const source = user ? await fetchFrame(avatar(user, guild)) : url ? await fetchFrame(url) : await commandImage(channel);
        const active = () => token === generation && channel === SelectedChannelStore.getChannelId() && currentDraft(channel) === draft;
        if (!source || !active()) return;
        await animate(source, size, delay, token, channel, active);
        if (active()) replaceLastInDraft?.("", channel, draft, draft);
    } catch (error) {
        if (token === generation) showToast?.(error instanceof Error ? error.message : String(error), "critical");
    } finally {
        if (token === generation) busy = false;
    }
}

function onEnter(event: KeyboardEvent) {
    if (event.key !== "Enter" || event.shiftKey || event.altKey || event.ctrlKey || event.metaKey || !event.textInputFocused) return;
    const channel = SelectedChannelStore.getChannelId();
    const draft = channel && currentDraft(channel);
    if (!channel || !draft || /(?:^|\s)@[^\s]*$/.test(draft)) return;
    event.preventDefault();
    if (event.repeat || busy) return;
    const token = generation;
    setTimeout(() => {
        if (token !== generation || channel !== SelectedChannelStore.getChannelId() || currentDraft(channel) !== draft) return;
        if (draft.trim().toLowerCase() === "/petpet") {
            // A leading space dismisses Phoenix’s command list but keeps @mention suggestions.
            replaceLastInDraft?.(" /petpet ", channel, draft, draft);
            return;
        }
        void generate(channel, draft);
    }, 0);
}

function updatePicker(channel: string | null, draft?: string) {
    const text = channel && (draft ?? currentDraft(channel));
    if (!text || !replaceLastInDraft || !commandPattern.test(text)) {
        if (!removeOptions) return;
        removeOptions();
        removeOptions = undefined;
        removeKeyListener("keydown", onEnter);
        return;
    }
    if (removeOptions) return;
    const choices = ["User", "URL", "Image"];
    removeOptions = addChatBarButton("petpet-options", {
        chat: "main",
        // Keep active command choices reachable when Collapsible UI hides idle actions.
        chatBarButtonWrapper: { open: true, priority: 1 },
        node: { type: "row", gap: 3, children: choices.map((label): Equicord.UiNode => ({
            type: "button", label, id: label.toLowerCase(), action: label.toLowerCase(), size: "small",
        })) },
        onAction: ({ action }) => { if (action) choose(action); },
    });
    addKeyListener("keydown", onEnter);
}

definePlugin({
    name: "PetPet",
    description: "Adds a /petpet slash command to create headpet gifs from any image",
    tags: ["Fun", "Commands"],
    authors: [Devs.Ven, Devs.u32],
    isVencord: true,
    settings,
    start() {
        updatePicker(SelectedChannelStore.getChannelId());
    },
    gateway: {
        "equicord:draft-change"({ channelId, draft }: { channelId: string; draft: string; }) {
            if (channelId === SelectedChannelStore.getChannelId()) updatePicker(channelId, draft);
        },
        "equicord:channel-select"({ channelId }: { channelId: string; }) {
            updatePicker(channelId);
        },
    },
    toolboxActions: {
        async "PetPet from File"() {
            const token = generation;
            try {
                const [file] = await pickFiles({ accept: ".png,.jpg,.jpeg,.webp,.gif" }) ?? [];
                if (!file || token !== generation) return;
                const [source] = await decode(file.bytes);
                if (!source) throw new Error("No image frame found.");
                if (token === generation) await animate(source, settings.store.resolution, settings.store.delay, token);
            } catch (error) {
                if (token === generation) showToast?.(String(error), "critical");
            }
        },
    },
    commands: [{
        inputType: ApplicationCommandInputType.BUILT_IN,
        name: "petpet",
        description: "Create a headpet GIF from an image, URL or user avatar",
        options: [
            { name: "delay", description: "Frame delay in milliseconds (minimum 20)", type: ApplicationCommandOptionType.INTEGER },
            { name: "resolution", description: "Override the GIF size in pixels", type: ApplicationCommandOptionType.INTEGER },
            { name: "image", description: "Image to pet", type: ApplicationCommandOptionType.ATTACHMENT },
            { name: "url", description: "HTTPS image URL", type: ApplicationCommandOptionType.STRING },
            { name: "user", description: "User avatar to pet", type: ApplicationCommandOptionType.USER },
            { name: "no-server-pfp", description: "Use the regular Discord avatar instead of the server avatar", type: ApplicationCommandOptionType.BOOLEAN },
        ],
        async execute(opts, ctx) {
            const token = generation;
            try {
                const delay = Number(findOption(opts, "delay", settings.store.delay));
                const size = Number(findOption(opts, "resolution", settings.store.resolution));
                validateOptions(size, delay);
                if (opts.filter(o => ["image", "url", "user"].includes(o.name)).length > 1) throw new Error("Choose one image source.");
                const user = findOption(opts, "user", "");
                const url = user ? avatar(user, findOption(opts, "no-server-pfp", !settings.store.useServerAvatar) ? undefined : ctx.guild) : findOption(opts, "url", "");
                const source = url ? await fetchFrame(url) : await commandImage(ctx.channel.id);
                if (source && token === generation) await animate(source, size, delay, token, ctx.channel.id);
            } catch (error) {
                if (token === generation) sendBotMessage(ctx.channel.id, { content: String(error) });
            }
        },
    }],
    stop() {
        generation++;
        busy = false;
        updatePicker(null);
        hands = undefined;
    },
});
