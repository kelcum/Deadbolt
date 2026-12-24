import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { RestAPI } from "@api/RestAPI";
import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { confirmAction, openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

import { type CustomBadge, loadCustomBadges } from "../shared/customBadges";

const API = "https://api.xan.gripe/v1/badge-shares";
const AUTH_KEY = "Deadbolt_BadgeShareAuth";
const CLIENT_ID = "1543028384215474206";
const REDIRECT = "https://api.xan.gripe/v1/admin/auth/callback";
const NOTE_MAX = 200;
const REFRESH_MS = 60_000;

interface Auth {
    token: string;
    expires: number;
}

let badges: CustomBadge[] = [];
let timer: ReturnType<typeof setInterval> | undefined;

const load = async () => { badges = await loadCustomBadges(); };
const myId = () => UserStore.getCurrentUser()!.id;
const owns = (badge: CustomBadge, userId: string) => badge.users.includes(userId) && !badge.shared?.includes(userId);
const groupName = (group: CustomBadge[]) => group.map(badge => badge.name).join(" + ");
const errorText = (error: any): string => error.body?.message ?? error.message ?? String(error);

function groupsOf(list: CustomBadge[]) {
    const seen = new Set<string>();
    const groups: CustomBadge[][] = [];
    for (const badge of list) {
        if (seen.has(badge.id)) continue;
        const pair = list.find(other => other.id === badge.pair);
        const group = pair ? [badge, pair] : [badge];
        for (const { id } of group) seen.add(id);
        groups.push(group);
    }
    return groups;
}

const ownedGroups = (userId: string) => groupsOf(badges.filter(badge => owns(badge, userId)));

const offline = () => { throw new Error("Couldn't reach xan.gripe. Check your connection and try again."); };

function linkAccount() {
    return new Promise<string>((resolve, reject) => {
        let linking = false;
        const cancelled = () => {
            if (!linking) reject(new Error("You didn't link your account."));
        };
        const modal = openModal({
            title: "Link your Discord account",
            size: "sm",
            body: { type: "text", text: "Deadbolt's badge service needs to know who you are before you can share badges. It only gets your username, avatar and ID." },
            footer: [
                { label: "Cancel", action: "cancel", variant: "secondary" },
                { label: "Link", action: "link", variant: "primary" },
            ],
            onAction(action) {
                if (action === "link") {
                    linking = true;
                    createSession().then(resolve, reject);
                } else {
                    cancelled();
                }
                modal.close();
            },
            onClose: cancelled,
        });
        if (!modal.native) reject(new Error("Could not open the link window."));
    });
}

async function createSession() {
    const query = { client_id: CLIENT_ID, response_type: "token", redirect_uri: REDIRECT, scope: "identify" };
    const { body: { location } } = await RestAPI.post<{ location: string; }>({ url: "/oauth2/authorize", query, body: { permissions: "0", authorize: true } });
    const token = /[#&]access_token=([^&]+)/.exec(location)?.[1];
    if (!token) throw new Error("Discord didn't hand over a login. Try again.");
    const res = await fetch(`${API}/session`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ token: decodeURIComponent(token) }) }).catch(offline);
    const session = await res.json().catch(() => ({}));
    if (!res.ok) throw new Error(session.error ?? `Linking failed (${res.status}). Try again in a bit.`);
    if (session.userId !== myId()) throw new Error("That login was for a different account.");
    await DataStore.update<Record<string, Auth>>(AUTH_KEY, all => ({ ...all, [session.userId]: { token: session.token, expires: session.expires } }));
    return session.token as string;
}

async function post(path: string, payload: Record<string, string>) {
    const auth = (await DataStore.get<Record<string, Auth>>(AUTH_KEY))?.[myId()];
    const token = auth && auth.expires > Date.now() + 60_000 ? auth.token : await linkAccount();
    const res = await fetch(API + path, { method: "POST", headers: { "content-type": "application/json", authorization: `Bearer ${token}` }, body: JSON.stringify(payload) }).catch(offline);
    const body = await res.json().catch(() => ({}));
    if (res.status === 401) await DataStore.update<Record<string, Auth>>(AUTH_KEY, all => {
        const { [myId()]: _, ...rest } = all ?? {};
        return rest;
    });
    if (!res.ok) throw new Error(body.error ?? `Something went wrong (${res.status}). Try again in a bit.`);
}

const share = (group: CustomBadge[], to: string) => post("/direct", { badge: group[0].id, to });

function confirmShare(group: CustomBadge[], userId: string) {
    const user = UserStore.getUser(userId);
    confirmAction({
        title: "Share this badge?",
        body: `${user?.global_name ?? user?.username ?? "This person"} gets ${groupName(group)} on their profile for everyone on Deadbolt.`,
        confirmText: "Share",
        onConfirm() {
            share(group, userId).then(() => showToast?.(`Shared ${groupName(group)}.`, "success"), error => showToast?.(errorText(error), "critical"));
        },
    });
}

function openRequest(group: CustomBadge[], owner: string) {
    let note = "";
    const modal = openModal({
        title: `Request ${groupName(group)}`,
        size: "sm",
        body: {
            type: "stack",
            gap: 12,
            children: [
                { type: "text", text: "The owner gets your request and decides whether to share it." },
                { type: "input", id: "badge-note", value: "", placeholder: "Add a note (optional)", multiline: true, action: "note" },
            ],
        },
        footer: [
            { label: "Cancel", action: "cancel", variant: "secondary" },
            { label: "Send request", action: "send", variant: "primary" },
        ],
        onAction(action, value) {
            if (action === "note") {
                note = value ?? "";
                return;
            }
            modal.close();
            if (action === "send") post("", { owner, badge: group[0].id, note: note.trim().slice(0, NOTE_MAX) })
                .then(() => showToast?.("Request sent.", "success"), error => showToast?.(errorText(error), "critical"));
        },
    });
}

definePlugin({
    name: "BadgeShare",
    description: "Share your custom Deadbolt badges with /sharebadge or by right clicking someone, and ask others for theirs the same way.",
    authors: [DeadboltDevs.K3],
    tags: ["Appearance"],
    enabledByDefault: true,

    contextMenus: {
        "user-context"(children, { userId }) {
            const me = UserStore.getCurrentUser()?.id;
            if (!me || !userId || userId === me) return;
            const giveable = ownedGroups(me).filter(([badge]) => !badge.users.includes(userId));
            if (giveable.length) children.push({
                id: "vc-badge-share-give",
                label: "Share a badge",
                children: giveable.map(group => ({ id: `vc-badge-share-give-${group[0].id}`, label: groupName(group), onClick: () => confirmShare(group, userId) })),
            });
            const wanted = groupsOf(badges.filter(badge => owns(badge, userId) && !badge.users.includes(me)));
            if (wanted.length) children.push({
                id: "vc-badge-share-user",
                label: "Request a badge",
                children: wanted.map(group => ({ id: `vc-badge-share-${group[0].id}`, label: groupName(group), onClick: () => openRequest(group, userId) })),
            });
        },
    },

    commands: [
        {
            name: "sharebadge",
            description: "Share one of your custom Deadbolt badges with someone.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [
                { name: "badge", description: "The name of your badge", type: ApplicationCommandOptionType.STRING, required: true },
                { name: "user", description: "Who gets it", type: ApplicationCommandOptionType.USER, required: true },
            ],
            async execute(args, ctx) {
                const reply = (content: string) => { sendBotMessage(ctx.channel.id, { content }); };
                const name = findOption(args, "badge", "").trim().toLowerCase();
                const to = findOption(args, "user", "");
                await load();
                const groups = ownedGroups(myId());
                const group = groups.find(g => g.some(badge => badge.name.toLowerCase() === name)) ?? groups.find(g => g.some(badge => badge.name.toLowerCase().includes(name)));
                if (!group) return reply(groups.length ? `You don't have a badge called "${name}". Yours are: ${groups.map(g => `**${groupName(g)}**`).join(", ")}.` : "You don't have any custom badges to share yet.");
                try {
                    await share(group, to);
                    reply(`Shared **${groupName(group)}** with <@${to}>. It shows up for everyone on Deadbolt within a few minutes.`);
                } catch (error) {
                    reply(`Couldn't share **${groupName(group)}**: ${errorText(error)}`);
                }
            },
        },
        {
            name: "mybadges",
            description: "List your custom Deadbolt badges and who you share them with.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                await load();
                const me = myId();
                const owned = ownedGroups(me).map(group => {
                    const shared = group[0].shared?.filter(id => group[0].users.includes(id)) ?? [];
                    return `- **${groupName(group)}**${shared.length ? ` · shared with ${shared.map(id => `<@${id}>`).join(", ")}` : ""}`;
                });
                const received = groupsOf(badges.filter(badge => badge.shared?.includes(me) && badge.users.includes(me))).map(group => {
                    const owner = group[0].users.find(id => !group[0].shared?.includes(id));
                    return `- **${groupName(group)}**${owner ? ` · from <@${owner}>` : ""}`;
                });
                sendBotMessage(ctx.channel.id, {
                    content: [
                        owned.length ? `**Your badges**\n${owned.join("\n")}` : "You don't own any custom badges yet.",
                        received.length ? `**Shared with you**\n${received.join("\n")}` : "",
                        owned.length ? "Share one with `/sharebadge`." : "",
                    ].filter(Boolean).join("\n\n"),
                });
            },
        },
    ],

    async start() {
        timer = setInterval(load, REFRESH_MS);
        await load();
    },

    stop() {
        clearInterval(timer);
    },
});
