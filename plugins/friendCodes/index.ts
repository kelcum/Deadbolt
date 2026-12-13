const { definePlugin, RestAPI, native, ui } = equicord;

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
            ? `Friend Codes - ${invites.length}\n\n${invites.map(formatInviteLine).join("\n")}`
            : "You don't have any friend codes yet.";
        if (invites.length) {
            native.copyToClipboard?.(`https://discord.gg/${invites[0].code}`);
        }
        const modal = ui.modals.open({
            title: "Your Friend Codes",
            size: "md",
            body: { type: "text", text: invites.length ? `${body}\n\nCopied first code link to clipboard.` : body },
            footer: [
                { id: "fc-revoke", label: "Revoke all Friend Codes", variant: "danger", disabled: !invites.length, action: "revoke" },
                { id: "fc-create", label: "Create Friend Code", variant: "primary", action: "create" },
            ],
            onAction(action) {
                modal.close();
                if (action === "revoke") {
                    void RestAPI.del("/users/@me/invites")
                        .then(() => native.showToast?.("FriendCodes: revoked all friend codes.", "success"))
                        .catch(() => native.showToast?.("FriendCodes: failed to revoke friend codes.", "danger"));
                    return;
                }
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
            location: "channeltoolbar",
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
});
