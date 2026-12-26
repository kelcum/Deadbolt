import { RestAPI } from "@api/RestAPI";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { confirmAction, openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

interface Invite {
    code: string;
    expires_at?: string | null;
    uses: number;
    max_uses: number;
}

const url = "/users/@me/invites";
let panel: Equicord.CustomModalHandle | undefined;

function details(invite: Invite) {
    const expires = invite.expires_at ? Date.parse(invite.expires_at) : NaN;
    const expiry = Number.isFinite(expires) ? "Expires " + new Date(expires).toLocaleString() : "No expiry";
    return expiry + " · " + invite.uses + "/" + (invite.max_uses || "∞") + " uses";
}

function openCodes() {
    if (panel) return;
    let invites: Invite[] = [];
    let busy = false;
    let confirm = false;
    let error = "";

    function render(): Equicord.UiNode {
        if (confirm) return {
            type: "stack", gap: 10, children: [
                { type: "text", text: "Revoke all friend codes? Anyone with an existing link will lose access to it." },
                { type: "button", id: "cancel", action: "cancel", label: "Cancel" },
                { type: "button", id: "confirm", action: "confirm", label: "Revoke All Friend Codes", variant: "danger" },
            ],
        };
        const children: Equicord.UiNode[] = [
            { type: "heading", title: "Friend Codes (" + invites.length + ")" },
            { type: "row", gap: 8, wrap: true, children: [
                { type: "button", id: "create", action: "create", label: "Create Friend Code", disabled: busy },
                { type: "button", id: "refresh", action: "refresh", label: "Refresh", disabled: busy },
                { type: "button", id: "revoke", action: "revoke", label: "Revoke All", variant: "danger_secondary", disabled: busy || !invites.length },
            ] },
        ];
        if (busy) children.push({ type: "text", text: "Updating friend codes…", color: "muted" });
        else if (error) children.push({ type: "text", text: error, color: "danger" });
        else if (!invites.length) children.push({ type: "text", text: "You have no friend codes yet." });
        invites.forEach((invite, i) => children.push({
            type: "row", gap: 8, wrap: true, children: [
                { type: "text", text: invite.code, weight: 600 },
                { type: "text", text: details(invite), color: "muted" },
                { type: "button", id: "copy-" + i, action: "copy:" + i, label: "Copy", disabled: busy },
            ],
        }));
        return { type: "stack", gap: 10, children };
    }

    async function request(action: "create" | "refresh" | "confirm") {
        busy = true;
        confirm = false;
        error = "";
        modal.update({ body: render() });
        try {
            if (action === "create") {
                const { body } = await RestAPI.post<Invite>({ url, body: {} });
                if (!body?.code) throw new Error();
                invites.push(body);
            } else if (action === "confirm") {
                await RestAPI.del({ url });
                invites = [];
            } else {
                const { body } = await RestAPI.get<Invite[]>({ url });
                if (!Array.isArray(body)) throw new Error();
                invites = body.filter(invite => invite?.code);
            }
        } catch {
            error = "Could not update friend codes. Refresh to check their current status.";
        } finally {
            busy = false;
            if (panel === modal) modal.update({ body: render() });
        }
    }

    const modal = openModal({
        title: "Your Friend Codes",
        body: render(),
        onAction(action) {
            if (busy || panel !== modal) return;
            if (confirm) {
                if (action === "confirm") return void request(action);
                if (action !== "cancel") return;
                confirm = false;
            } else if (action === "create" || action === "refresh") {
                return void request(action);
            } else if (action === "revoke" && invites.length) {
                confirm = true;
            } else if (action.startsWith("copy:")) {
                const invite = invites[Number(action.slice(5))];
                if (!invite) return;
                const copied = copyToClipboard?.("https://discord.gg/" + invite.code);
                showToast?.(copied ? "Friend link copied" : "Could not copy link", copied ? "success" : "danger");
                return;
            }
            modal.update({ body: render() });
        },
        onClose() {
            if (panel === modal) panel = undefined;
        },
    });
    if (!modal.native) return;
    panel = modal;
    void request("refresh");
}

interface FriendInvite {
    code: string;
    expires_at?: string;
    uses: number;
    max_uses: number;
}

let invites: FriendInvite[] = [];
let loading = false;
let loadedOnce = false;
let errorText = "";
let copied = "";
let copyTimer: number | undefined;
const panels = new Set<() => void>();

function refreshPanels(): void {
    for (const refresh of panels) refresh();
    equicord.refreshSettingsTab();
}

function formatExpiry(expiresAt?: string): string {
    const ms = expiresAt ? Date.parse(expiresAt) : NaN;
    return Number.isFinite(ms) ? `<t:${Math.floor(ms / 1000)}:R>` : "unknown";
}

function buildPanelBody(): Equicord.UiNode {
    const children: Equicord.UiNode[] = [
        {
            type: "row",
            gap: 8,
            justify: "between",
            align: "center",
            children: [
                { type: "heading", title: `Friend Codes (${invites.length})` },
                {
                    type: "row",
                    gap: 6,
                    children: [
                        { type: "button", id: "fc-refresh", label: "Refresh", icon: "icons/Refresh.svg", variant: "secondary", size: "small", disabled: loading, action: "refresh" },
                        { type: "button", id: "fc-create", label: "Create Friend Code", icon: "icons/PlusSmall.svg", variant: "positive", size: "small", disabled: loading, action: "create" },
                        { type: "button", id: "fc-revoke", label: "Revoke All", icon: "icons/Trash.svg", variant: "critical-primary", size: "small", disabled: loading || invites.length === 0, action: "revoke" },
                    ],
                },
            ],
        },
    ];

    if (errorText) {
        children.push({ type: "notice", color: "danger", text: errorText });
    }

    if (loading && !invites.length) {
        children.push({ type: "text", text: "Loading friend codes...", color: "muted" });
    } else if (!invites.length) {
        children.push({ type: "text", text: "You don't have any friend codes yet.", color: "muted" });
    } else {
        for (const invite of invites) {
            children.push({
                type: "card",
                padding: 10,
                bordered: true,
                children: [
                    {
                        type: "row",
                        gap: 8,
                        justify: "between",
                        align: "center",
                        children: [
                            {
                                type: "stack",
                                gap: 2,
                                flexGrow: 1,
                                children: [
                                    { type: "text", text: invite.code, weight: 600 },
                                    {
                                        type: "markdown",
                                        text: `Expires ${formatExpiry(invite.expires_at)} · ${invite.uses ?? 0}/${invite.max_uses ?? "?"} uses`,
                                        size: 12,
                                        color: "muted",
                                    },
                                ],
                            },
                            {
                                type: "button",
                                id: `fc-copy-${invite.code}`,
                                label: copied === invite.code ? "Copied!" : "Copy",
                                icon: "icons/Copy.svg",
                                variant: copied === invite.code ? "positive" : "primary",
                                size: "small",
                                action: `copy:${invite.code}`,
                            },
                        ],
                    },
                ],
            });
        }
    }

    return { type: "stack", gap: 10, children };
}

async function loadInvites(): Promise<void> {
    if (loading) return;
    loadedOnce = true;
    loading = true;
    errorText = "";
    refreshPanels();
    try {
        const res = await RestAPI.get<FriendInvite[]>({ url: "/users/@me/invites" });
        invites = Array.isArray(res.body) ? res.body : [];
    } catch {
        errorText = "Failed to load friend codes.";
    } finally {
        loading = false;
        refreshPanels();
    }
}

async function createInvite(): Promise<void> {
    if (loading) return;
    loading = true;
    errorText = "";
    refreshPanels();
    try {
        const res = await RestAPI.post<FriendInvite>({ url: "/users/@me/invites", body: {} });
        if (!res.body?.code) throw new Error("Missing friend code");
        invites = [...invites, res.body];
    } catch {
        errorText = "Failed to create a friend code.";
    } finally {
        loading = false;
        refreshPanels();
    }
}

function revokeAllInvites(): void {
    confirmAction({
        title: "Revoke All Friend Codes",
        body: "Revoke every active friend code on your account?",
        confirmText: "Revoke All",
        async onConfirm() {
            if (loading || !invites.length) return;
            loading = true;
            errorText = "";
            refreshPanels();
            try {
                await RestAPI.del({ url: "/users/@me/invites" });
                invites = [];
                showToast?.("Revoked all friend codes.", "success");
            } catch {
                errorText = "Failed to revoke friend codes.";
            } finally {
                loading = false;
                refreshPanels();
            }
        },
    });
}

function handleAction(action: string): void {
    if (action === "refresh") {
        void loadInvites();
    } else if (action === "create") {
        void createInvite();
    } else if (action === "revoke") {
        revokeAllInvites();
    } else if (action.startsWith("copy:")) {
        const code = action.slice(5);
        if (!invites.some(invite => invite.code === code)) return;
        if (!copyToClipboard?.(`https://discord.gg/${code}`)) {
            showToast?.("Could not copy friend code.", "warning");
            return;
        }
        if (copyTimer !== undefined) clearTimeout(copyTimer);
        copied = code;
        refreshPanels();
        copyTimer = setTimeout(() => {
            copied = "";
            copyTimer = undefined;
            refreshPanels();
        }, 1000);
    }
}

function openFriendCodesModal(): void {
    const refresh = () => modal.update({ body: buildPanelBody() });
    const modal = openModal({
        title: "Your Friend Codes",
        size: "md",
        body: buildPanelBody(),
        onAction: handleAction,
        onClose() {
            panels.delete(refresh);
        },
    });
    panels.add(refresh);
    void loadInvites();
}

definePlugin({
    name: "FriendCodes",
    description: "Create, copy and revoke friend codes from the toolbox.",
    tags: ["Friends", "Utility"],
    authors: [Devs.HypedDomi],
    toolboxActions: { "Your Friend Codes": openCodes },
    settingsAboutComponent() {
        if (!loadedOnce && !loading) {
            void loadInvites();
        }
        return buildPanelBody();
    },

    onAboutAction: handleAction,

    stop() {
        panels.clear();
        if (copyTimer !== undefined) clearTimeout(copyTimer);
        copyTimer = undefined;
        copied = "";
        invites = [];
        loading = loadedOnce = false;
        errorText = "";
        panel?.close();
        panel = undefined;
    },
});
