/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { definePluginSettings } from "@api/Settings";
import { Paragraph } from "@components/Paragraph";
import { Devs } from "@utils/constants";
import { Margins } from "@utils/margins";
import definePlugin, { OptionType } from "@utils/types";
import type { Channel, RenderModalProps } from "@vencord/discord-types";
import { ChannelStore, Menu, Modal, openModal, TextInput, useState } from "@webpack/common";

const REPO = /^[\w.-]+\/[\w.-]+$/;
const SKIP = /```[\s\S]*?```|`[^`\n]*`|\[[^\]\n]*\]\([^)\n]*\)|<?https?:\/\/\S+/g;

const settings = definePluginSettings({
    repos: {
        type: OptionType.STRING,
        description: "Which repo #123 points to, one per line as channel or server ID = owner/repo. Right click a channel or server to set it.",
        default: "",
        multiline: true
    },
    fullRefs: {
        type: OptionType.BOOLEAN,
        description: "Also link owner/repo#123 anywhere.",
        default: true
    }
});

function repoMap() {
    const map = new Map<string, string>();
    for (const line of settings.store.repos.split("\n")) {
        const [id, repo] = line.split("=").map(s => s.trim());
        if (id && repo && REPO.test(repo)) map.set(id, repo);
    }
    return map;
}

function setRepo(id: string, repo: string) {
    const map = repoMap();
    if (repo) map.set(id, repo);
    else map.delete(id);
    settings.store.repos = [...map].map(([k, v]) => `${k} = ${v}`).join("\n");
}

function repoFor(channel: Channel | undefined, map: Map<string, string>) {
    if (!channel) return undefined;
    return map.get(channel.id) ?? (channel.parent_id ? map.get(channel.parent_id) ?? map.get(ChannelStore.getChannel(channel.parent_id)?.parent_id ?? "") : undefined) ?? map.get(channel.guild_id ?? "");
}

function link(repo: string, number: string, label: string) {
    return `[${label}](<https://github.com/${repo}/issues/${number}>)`;
}

function convert(text: string, repo: string | undefined) {
    let out = text;
    if (settings.store.fullRefs) out = out.replace(/(?<![\w/[])([\w.-]+\/[\w.-]+)#(\d{1,7})\b/g, (m, r: string, n: string) => link(r, n, m));
    if (repo) out = out.replace(/(?<![\w/#[\]-])#(\d{1,7})\b/g, (m, n: string) => link(repo, n, m));
    return out;
}

function linkify(content: string, repo: string | undefined) {
    let result = "";
    let last = 0;
    for (const match of content.matchAll(SKIP)) {
        result += convert(content.slice(last, match.index), repo) + match[0];
        last = match.index + match[0].length;
    }
    return result + convert(content.slice(last), repo);
}

function RepoModal({ modalProps, id, name }: { modalProps: RenderModalProps; id: string; name: string; }) {
    const [repo, setValue] = useState(repoMap().get(id) ?? "");
    const valid = !repo.trim() || REPO.test(repo.trim());

    return (
        <Modal
            {...modalProps}
            size="sm"
            title={`GitHub repo for ${name}`}
            actions={[
                { text: "Save", variant: "primary", disabled: !valid, onClick: () => { setRepo(id, repo.trim()); modalProps.onClose(); } },
                { text: "Cancel", variant: "secondary", onClick: modalProps.onClose }
            ]}
        >
            <Paragraph className={Margins.bottom8}>When you send #123 here, it becomes a link to that issue or pull request. Leave it empty to stop.</Paragraph>
            <TextInput value={repo} onChange={setValue} placeholder="owner/repo" autoFocus />
        </Modal>
    );
}

function menuItem(id: string, name: string) {
    const current = repoMap().get(id);
    return (
        <Menu.MenuItem
            id="vc-issue-linker"
            label={current ? `GitHub Repo: ${current}` : "Set GitHub Repo"}
            action={() => openModal(props => <RepoModal modalProps={props} id={id} name={name} />)}
        />
    );
}

const channelMenu: NavContextMenuPatchCallback = (children, { channel }: { channel?: Channel; }) => {
    if (channel?.guild_id) children.push(menuItem(channel.id, `#${channel.name}`));
};

const guildMenu: NavContextMenuPatchCallback = (children, { guild }: { guild?: { id: string; name: string; }; }) => {
    if (guild) children.push(menuItem(guild.id, guild.name));
};

export default definePlugin({
    name: "IssueLinker",
    description: "Turns #123 into a link to a GitHub issue when you send it, using the repo you pick for that channel or server, and owner/repo#123 anywhere.",
    tags: ["Chat", "Developers"],
    authors: [Devs.K3],
    settings,

    contextMenus: {
        "channel-context": channelMenu,
        "guild-context": guildMenu
    },

    onBeforeMessageSend(channelId, message) {
        const map = repoMap();
        const repo = repoFor(ChannelStore.getChannel(channelId), map);
        if (!repo && !settings.store.fullRefs) return;
        message.content = linkify(message.content, repo);
    }
});
