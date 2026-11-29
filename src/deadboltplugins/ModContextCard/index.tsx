/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { Text } from "@components/Text";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import { copyWithToast, getUniqueUsername } from "@utils/discord";
import definePlugin from "@utils/types";
import type { RenderModalProps, User } from "@vencord/discord-types";
import { GuildMemberStore, GuildRoleStore, GuildStore, Menu, Modal, moment, openModal, SnowflakeUtils, useStateFromStores } from "@webpack/common";

const cl = classNameFactory("vc-modcontextcard-");

const FLAGS = {
    DID_REJOIN: 1,
    BYPASSES_VERIFICATION: 4,
    QUARANTINED_NAME: 128,
    QUARANTINED_BIO: 256,
    QUARANTINED_TAG: 1024
} as const;

function when(time: number) {
    return `${moment(time).format("LL")} (${moment(time).fromNow()})`;
}

function MemberCard({ modalProps, guildId, user }: { modalProps: RenderModalProps; guildId: string; user: User; }) {
    const member = useStateFromStores([GuildMemberStore], () => GuildMemberStore.getMember(guildId, user.id), [guildId, user.id]);
    const created = SnowflakeUtils.extractTimestamp(user.id);
    const rows: [string, string][] = [["Account created", when(created)]];
    const flags: string[] = [];

    if (member) {
        const now = Date.now();
        const joined = member.joinedAt ? new Date(member.joinedAt).getTime() : null;
        const timeout = member.communicationDisabledUntil ? new Date(member.communicationDisabledUntil).getTime() : 0;
        const unusual = member.unusualDMActivityUntil ? new Date(member.unusualDMActivityUntil).getTime() : 0;
        const highest = member.highestRoleId ? GuildRoleStore.getRole(guildId, member.highestRoleId) : null;

        if (joined) rows.push(["Joined server", when(joined)]);
        if (joined) rows.push(["Account age when joining", moment.duration(joined - created).humanize()]);
        if (member.nick) rows.push(["Server nickname", member.nick]);
        rows.push(["Roles", member.roles.length ? `${member.roles.length}, highest ${highest?.name ?? "unknown"}` : "None"]);
        if (member.premiumSince) rows.push(["Boosting since", when(new Date(member.premiumSince).getTime())]);
        if (timeout > now) rows.push(["Timed out until", moment(timeout).format("LLL")]);

        if (member.flags & FLAGS.DID_REJOIN) flags.push("Left and joined again");
        if (member.flags & FLAGS.BYPASSES_VERIFICATION) flags.push("Skips the verification level");
        if (member.isPending) flags.push("Hasn't passed membership screening yet");
        if (member.flags & (FLAGS.QUARANTINED_NAME | FLAGS.QUARANTINED_BIO | FLAGS.QUARANTINED_TAG)) flags.push("Quarantined by AutoMod");
        if (unusual > now) flags.push("Flagged by Discord for unusual DM activity");
    } else rows.push(["Membership", "Not in this server, or not loaded yet"]);

    if (user.bot) flags.push("Bot account");
    if (Date.now() - created < 7 * 86_400_000) flags.push("Account is less than a week old");

    return (
        <Modal
            {...modalProps}
            title={`${getUniqueUsername(user)} in ${GuildStore.getGuild(guildId)?.name ?? "this server"}`}
            actions={[
                { text: "Copy User ID", variant: "secondary", onClick: () => copyWithToast(user.id, "User ID copied.") },
                { text: "Close", variant: "primary", onClick: modalProps.onClose }
            ]}
        >
            <div className={cl("grid")}>
                {rows.map(([label, value]) => (
                    <div key={label} className={cl("row")}>
                        <Text size="xs" weight="semibold" className={cl("label")}>{label}</Text>
                        <Text size="sm">{value}</Text>
                    </div>
                ))}
            </div>
            {flags.length ? (
                <div className={cl("flags")}>
                    {flags.map(f => <div key={f} className={cl("flag")}>{f}</div>)}
                </div>
            ) : null}
        </Modal>
    );
}

const patchUserMenu: NavContextMenuPatchCallback = (children, { user, guildId }: { user?: User; guildId?: string; }) => {
    if (!user || !guildId) return;
    children.push(
        <Menu.MenuItem
            id="vc-modcontextcard-open"
            label="Member Info"
            action={() => openModal(props => <MemberCard modalProps={props} guildId={guildId} user={user} />)}
        />
    );
};

export default definePlugin({
    name: "ModContextCard",
    description: "Adds Member Info to the member right click menu: account age, join date, roles, timeouts and warning signs on one card.",
    tags: ["Servers", "Utility"],
    authors: [Devs.K3],

    contextMenus: {
        "user-context": patchUserMenu
    }
});
