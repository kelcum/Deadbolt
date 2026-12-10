const { definePlugin, messages, RestAPI, native, ui } = equicord;

interface FriendInvite {
    code: string;
    expires_at?: string;
    uses?: number;
    max_uses?: number;
}

let removeHeaderBtn: (() => void) | null = null;

function formatInviteLine(inv: FriendInvite): string {
    const expSec = inv.expires_at ? Math.round(Date.parse(inv.expires_at) / 1000) : 0;
    const expPart = Number.isFinite(expSec) && expSec > 0 ? `Expires <t:${expSec}:R>` : "Expires soon";
    const usesPart = typeof inv.uses === "number" && typeof inv.max_uses === "number"
        ? ` • ${inv.uses}/${inv.max_uses} uses`
        : typeof inv.max_uses === "number"
            ? ` • max ${inv.max_uses} uses`
            : "";
    return `https://discord.gg/${inv.code} (${expPart}${usesPart})`;
}

async function openFriendCodesPanel(): Promise<void> {
    try {
        const res = await RestAPI.get<FriendInvite[]>("/users/@me/invites");
        const invites = Array.isArray(res.body) ? res.body.filter(i => i?.code) : [];
        const body = invites.length
            ? `Friend Codes - ${invites.length}\n\n${invites.map(formatInviteLine).join("\n")}\n\nUse /friendcode revoke to revoke all codes.`
            : "You don't have any friend codes yet.";
        if (invites.length) {
            native.copyToClipboard?.(`https://discord.gg/${invites[0].code}`);
        }
        ui.modals.confirm({
            title: "Your Friend Codes",
            body: invites.length ? `${body}\n\nCopied first code link to clipboard.` : body,
            confirmText: "Create Friend Code",
            onConfirm() {
                void RestAPI.post<FriendInvite>({ url: "/users/@me/invites", body: {} })
                    .then(created => {
                        const inv = created.body;
                        if (!inv?.code) {
                            native.showToast?.("FriendCodes: Discord did not return a code.", "warning");
                            return;
                        }
                        const url = `https://discord.gg/${inv.code}`;
                        native.copyToClipboard?.(url);
                        native.showToast?.(`Created & copied Friend Code: ${url}`, "success");
                    })
                    .catch(() => native.showToast?.("FriendCodes: failed to create FriendCode.", "danger"));
            },
        });
    } catch {
        native.showToast?.("FriendCodes: failed to load friend codes.", "danger");
    }
}

definePlugin({
    name: "FriendCodes",
    description: "Generate FriendCodes to easily add friends",
    tags: ["Friends", "Utility"],
    authors: [{ name: "HypedDomi", id: "354191516979429376" }],

    start() {
        removeHeaderBtn = ui.headerBar.add("friend-codes-panel", {
            icon: "icons/UserPlus.svg",
            tooltip: "Your Friend Codes",
            onClick() {
                void openFriendCodesPanel();
            },
        });
    },

    stop() {
        removeHeaderBtn?.();
        removeHeaderBtn = null;
    },

    commands: [
        {
            name: "friendcode",
            description: "Generate, list, copy, or revoke your Discord FriendCode invite links",
            usage: "/friendcode [create|list|copy [code]|revoke]",
            execute(ctx) {
                const sub = (ctx.args[0] || "create").toLowerCase();
                if (sub === "list") {
                    void RestAPI.get<FriendInvite[]>("/users/@me/invites")
                        .then(res => {
                            const list = Array.isArray(res.body) ? res.body : [];
                            const lines = list.filter(i => i?.code).map(formatInviteLine);
                            messages.sendBotMessage(
                                ctx.channelId,
                                lines.length ? `Friend Codes - ${lines.length}:\n${lines.join("\n")}` : "You don't have any friend codes yet.",
                            );
                        })
                        .catch(() => messages.sendBotMessage(ctx.channelId, "FriendCodes: failed to list invites."));
                } else if (sub === "copy") {
                    const explicit = (ctx.args[1] || "").trim();
                    if (explicit) {
                        const url = explicit.startsWith("http") ? explicit : `https://discord.gg/${explicit}`;
                        native.copyToClipboard?.(url);
                        messages.sendBotMessage(ctx.channelId, `Copied FriendCode: ${url}`);
                    } else {
                        void RestAPI.get<FriendInvite[]>("/users/@me/invites")
                            .then(res => {
                                const first = Array.isArray(res.body) ? res.body.find(i => i?.code) : undefined;
                                if (!first?.code) {
                                    messages.sendBotMessage(ctx.channelId, "You don't have any friend codes yet.");
                                    return;
                                }
                                const url = `https://discord.gg/${first.code}`;
                                native.copyToClipboard?.(url);
                                messages.sendBotMessage(ctx.channelId, `Copied FriendCode: ${url}`);
                            })
                            .catch(() => messages.sendBotMessage(ctx.channelId, "FriendCodes: failed to load invites."));
                    }
                } else if (sub === "revoke") {
                    void RestAPI.del("/users/@me/invites")
                        .then(() => {
                            messages.sendBotMessage(ctx.channelId, "Revoked all FriendCodes.");
                        })
                        .catch(() => messages.sendBotMessage(ctx.channelId, "FriendCodes: failed to revoke invites."));
                } else {
                    void RestAPI.post<FriendInvite>({ url: "/users/@me/invites", body: {} })
                        .then(res => {
                            const inv = res.body;
                            if (!inv?.code) {
                                messages.sendBotMessage(ctx.channelId, "FriendCodes: Discord did not return an invite code.");
                                return;
                            }
                            const url = `https://discord.gg/${inv.code}`;
                            native.copyToClipboard?.(url);
                            messages.sendBotMessage(ctx.channelId, `Generated FriendCode (copied): ${formatInviteLine(inv)}`);
                        })
                        .catch(() => messages.sendBotMessage(ctx.channelId, "FriendCodes: failed to create FriendCode."));
                }
                return { cancel: true };
            },
        },
    ],
});
