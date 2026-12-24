import { RestAPI } from "@api/RestAPI";
import { GuildStore, UserStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import { formatDateTime, formatDay, fromNow } from "@utils/text";
import definePlugin from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

const FLAGS = {
    DID_REJOIN: 1,
    BYPASSES_VERIFICATION: 4,
    QUARANTINED_NAME: 128,
    QUARANTINED_BIO: 256,
    QUARANTINED_TAG: 1024,
} as const;

let card: Equicord.CustomModalHandle | undefined;

const when = (time: number) => `${formatDay(time)} (${fromNow(time)})`;

function body(guildId: string, userId: string, user: Record<string, any> | undefined, member: Record<string, any> | undefined, loading: boolean): Equicord.UiNode {
    const created = timestampFromSnowflake(userId);
    const rows: [string, string][] = [["Account created", when(created)]];
    const flags: string[] = [];

    if (member) {
        const now = Date.now();
        const joined = Date.parse(member.joined_at);
        const timeout = Date.parse(member.communication_disabled_until);
        const roleIds: string[] = member.roles ?? [];
        const highest = (GuildStore.getGuild(guildId)?.roles ?? [])
            .filter((role: Record<string, any>) => roleIds.includes(role.id))
            .sort((a: Record<string, any>, b: Record<string, any>) => b.position - a.position)[0];

        if (joined) {
            rows.push(["Joined server", when(joined)]);
            rows.push(["Account age when joining", joined - created < 60_000 ? "under a minute" : fromNow(Date.now() - (joined - created)).replace(" ago", "")]);
        }
        if (member.nick) rows.push(["Server nickname", member.nick]);
        rows.push(["Roles", roleIds.length ? `${roleIds.length}, highest ${highest?.name ?? "unknown"}` : "None"]);
        if (member.premium_since) rows.push(["Boosting since", when(Date.parse(member.premium_since))]);
        if (timeout > now) rows.push(["Timed out until", formatDateTime(timeout)]);

        if (member.flags & FLAGS.DID_REJOIN) flags.push("Left and joined again");
        if (member.flags & FLAGS.BYPASSES_VERIFICATION) flags.push("Skips the verification level");
        if (member.pending) flags.push("Hasn't passed membership screening yet");
        if (member.flags & (FLAGS.QUARANTINED_NAME | FLAGS.QUARANTINED_BIO | FLAGS.QUARANTINED_TAG)) flags.push("Quarantined by AutoMod");
        if (Date.parse(member.unusual_dm_activity_until) > now) flags.push("Flagged by Discord for unusual DM activity");
    } else rows.push(["Membership", loading ? "Loading..." : "Not in this server, or not loaded yet"]);

    if (user?.bot) flags.push("Bot account");
    if (Date.now() - created < 7 * 86_400_000) flags.push("Account is less than a week old");

    return {
        type: "stack",
        gap: 10,
        children: [
            ...rows.map(([label, value]): Equicord.UiNode => ({
                type: "stack",
                gap: 2,
                children: [
                    { type: "text", text: label.toUpperCase(), size: 12, weight: 600, color: "muted" },
                    { type: "text", text: value, size: 14 },
                ],
            })),
            ...(flags.length ? [{ type: "row" as const, gap: 6, wrap: true, children: flags.map((text): Equicord.UiNode => ({ type: "badge", text })) }] : []),
        ],
    };
}

async function open(guildId: string, userId: string) {
    let user = UserStore.getUser(userId);
    let member: Record<string, any> | undefined = GuildStore.getGuild(guildId)?.members
        ?.find((m: Record<string, any>) => (m.user?.id ?? m.user_id) === userId);
    const title = () => {
        const tag = user?.discriminator && user.discriminator !== "0" ? `#${user.discriminator}` : "";
        return `${user?.username ? user.username + tag : userId} in ${GuildStore.getGuild(guildId)?.name ?? "this server"}`;
    };

    card?.close();
    const modal = openModal({
        title: title(),
        body: body(guildId, userId, user, member, true),
        footer: [
            { label: "Copy User ID", action: "copy", variant: "secondary" },
            { label: "Close", action: "close", variant: "primary" },
        ],
        onAction(action) {
            if (action === "close") modal.close();
            else if (copyToClipboard?.(userId)) showToast?.("User ID copied.", "success");
        },
    });
    card = modal;

    const profile = await RestAPI.get<Record<string, any>>({
        url: `/users/${userId}/profile`,
        query: { guild_id: guildId, with_mutual_guilds: false, with_mutual_friends_count: false },
    }).then(response => response.body, () => undefined);
    if (profile) {
        user = profile.user ?? user;
        member = profile.guild_member && { ...member, ...profile.guild_member };
    }
    modal.update({ title: title(), body: body(guildId, userId, user, member, false) });
}

definePlugin({
    name: "ModContextCard",
    description: "Adds Member Info to the member right click menu: account age, join date, roles, timeouts and warning signs on one card.",
    authors: [DeadboltDevs.K3],
    tags: ["Servers", "Utility"],

    contextMenus: {
        "user-context"(children, { userId, guildId }) {
            if (!userId || !guildId) return;
            children.push({ id: "vc-modcontextcard-open", label: "Member Info", onClick: () => { open(guildId, userId); } });
        },
    },

    stop() {
        card?.close();
        card = undefined;
    },
});
