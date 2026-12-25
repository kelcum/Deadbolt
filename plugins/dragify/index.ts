import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, PermissionStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { addSurfacePropsProvider } from "@api/SurfaceClasses";
import { EquicordDevs, PermissionsBits } from "@utils/constants";
import { insertTextIntoChatInputBox } from "@utils/discord";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    userOutput: {
        type: OptionType.SELECT,
        description: "User drop output.",
        options: [
            { label: "Mention user", value: "mention", default: true },
            { label: "User ID", value: "id" },
        ],
    },
    channelOutput: {
        type: OptionType.SELECT,
        description: "Channel drop output.",
        options: [
            { label: "#channel mention", value: "mention", default: true },
            { label: "Channel link", value: "link" },
        ],
    },
    inviteExpireAfter: {
        type: OptionType.SELECT,
        description: "Invite expiration.",
        options: [
            { label: "30 minutes", value: 1800 },
            { label: "1 hour", value: 3600 },
            { label: "6 hours", value: 21600 },
            { label: "12 hours", value: 43200 },
            { label: "1 day", value: 86400 },
            { label: "7 days", value: 604800 },
            { label: "Never", value: 0, default: true },
        ],
    },
    inviteMaxUses: {
        type: OptionType.SELECT,
        description: "Invite max uses.",
        options: [
            { label: "No limit", value: 0, default: true },
            { label: "1 use", value: 1 },
            { label: "5 uses", value: 5 },
            { label: "10 uses", value: 10 },
            { label: "25 uses", value: 25 },
            { label: "50 uses", value: 50 },
            { label: "100 uses", value: 100 },
        ],
    },
    inviteTemporaryMembership: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Grant temporary membership.",
    },
    reuseExistingInvites: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Reuse existing invite instead of creating a new one.",
    },
    allowChatBodyDrop: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Allow dropping into the main chat body to insert text.",
    },
});

type Source = { kind: "member" | "ch" | "guild"; id: string; };
type Drag = { x: number; y: number; channel: string; source?: Source; target?: Equicord.SurfaceElement; };
let drag: Drag | undefined;
let removeSurface: (() => void) | undefined;

function sourceAt(path: Equicord.SurfaceElement[], x: number, y: number): Source | undefined {
    for (const node of path) {
        const { nativeId: kind, nativeKey: id } = node;
        if (!id || !/^\d{16,20}$/.test(id) || (kind !== "ch" && kind !== "member" && kind !== "guild")) continue;
        const rect = node.getBoundingClientRect();
        if (x < rect.left || x >= rect.right || y < rect.top || y >= rect.bottom) continue;
        if (kind === "ch" && !ChannelStore.getChannel(id)) continue;
        if (kind === "member" && !UserStore.getUser(id)) continue;
        if (kind === "guild" && !GuildStore.getGuild(id)) continue;
        return { kind, id };
    }
}

definePlugin({
    name: "Dragify",
    description: "Drop users, channels, or servers into chat to insert mentions or invites.",
    tags: ["Chat", "Servers", "Utility", "Voice"],
    authors: [EquicordDevs.justjxke],
    settings,
    start() {
        removeSurface = addSurfacePropsProvider("base", () => ({
            onMouseDownCapture(event) {
                drag = undefined;
                const channel = SelectedChannelStore.getChannelId();
                if (event.button !== 0 || !channel || event.defaultPrevented) return;
                const { clientX: x, clientY: y } = event;
                const path = event.composedPath();
                if (path.some(node => ["member-list", "channel-list-box", "rail"].includes(node.nativeId ?? ""))) {
                    drag = { x, y, channel, source: sourceAt(path, x, y) };
                }
            },
            onMouseMoveCapture(event) {
                if (!drag) return;
                if (!(event.buttons & 1)) {
                    drag = undefined;
                    return;
                }
                const path = event.composedPath();
                drag.source ??= sourceAt(path, drag.x, drag.y);
                drag.target = path.find(node => node.nativeId === "composer-area" ||
                    (settings.store.allowChatBodyDrop && node.nativeId === "chat-messages"));
            },
        }));
    },
    stop() {
        removeSurface?.();
        removeSurface = undefined;
        drag = undefined;
    },
    gateway: {
        async "equicord:mouseup"(event: Equicord.MouseEvent) {
            if (event.button !== 0) return;
            const drop = drag;
            drag = undefined;
            if (!drop?.source || !drop.target || drop.channel !== SelectedChannelStore.getChannelId()) return;
            const { clientX: x, clientY: y } = event;
            const rect = drop.target.getBoundingClientRect();
            if (Math.hypot(x - drop.x, y - drop.y) < 5 || x < rect.left || x >= rect.right || y < rect.top || y >= rect.bottom) return;

            const { kind, id } = drop.source;
            if (kind === "member") {
                insertTextIntoChatInputBox(settings.store.userOutput === "id" ? id : `<@${id}>`);
                return;
            }
            if (kind === "ch") {
                const guild = ChannelStore.getChannel(id)?.guild_id;
                insertTextIntoChatInputBox(!guild || settings.store.channelOutput === "link"
                    ? `https://discord.com/channels/${guild || "@me"}/${id}`
                    : `<#${id}>`);
                return;
            }

            const guild = GuildStore.getGuild(id);
            if (!guild) return;
            const preferred = [drop.channel, guild.system_channel_id, guild.rules_channel_id, guild.public_updates_channel_id];
            const channels = ChannelStore.getChannels().filter(ch =>
                ch.guild_id === id && ![1, 3, 4, 10, 11, 12].includes(ch.type) &&
                PermissionStore.can(PermissionsBits.CREATE_INSTANT_INVITE, ch)
            );
            const channel = preferred.map(key => channels.find(ch => ch.id === key)).find(Boolean) ??
                channels.sort((a, b) => (a.position ?? 0) - (b.position ?? 0) || a.id.localeCompare(b.id))[0];
            if (!channel) {
                showToast?.("No channel available for invites.", "warning");
                return;
            }
            try {
                const url = `/channels/${channel.id}/invites`;
                let code: string | undefined;
                if (settings.store.reuseExistingInvites) {
                    const { body } = await RestAPI.get({ url });
                    code = body.find((invite: Record<string, any>) =>
                        typeof invite?.code === "string" && invite.code &&
                        (!invite.expires_at || Date.parse(invite.expires_at) > Date.now()) &&
                        (!invite.max_uses || invite.uses == null || invite.uses < invite.max_uses)
                    )?.code;
                } else {
                    const { body } = await RestAPI.post({ url, body: {
                        max_age: settings.store.inviteExpireAfter,
                        max_uses: settings.store.inviteMaxUses,
                        temporary: settings.store.inviteTemporaryMembership,
                        unique: true,
                    } });
                    code = body.code;
                }
                if (!removeSurface || drop.channel !== SelectedChannelStore.getChannelId()) return;
                if (code) insertTextIntoChatInputBox(`https://discord.gg/${code}`);
                else showToast?.("No invite available.", "warning");
            } catch {
                showToast?.("Could not get an invite.", "critical");
            }
        },
    },
});
