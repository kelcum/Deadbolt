const { definePlugin, RestAPI, native, stores, ui } = equicord;

const OUTGOING_REQUEST = 4;
const outgoing = new Map<string, string>(); // userId -> username
const inFlight = new Set<string>();
const cleanups: (() => void)[] = [];
const profileSectionCleanups = new Map<string, () => void>();
let running = false;

function syncProfileSections(): void {
    for (const [uid, dispose] of profileSectionCleanups) {
        if (!running || !outgoing.has(uid)) {
            dispose();
            profileSectionCleanups.delete(uid);
        }
    }
    if (!running) return;
    for (const uid of outgoing.keys()) {
        if (profileSectionCleanups.has(uid)) continue;
        const dispose = ui.profileSections.add(
            `vc-cancel-outgoing-friend-request-${uid}`,
            {
                label: "Cancel Outgoing Friend Request",
                tooltip: "Cancel Outgoing Friend Request",
                icon: "icons/UserMinus.svg",
                color: "danger",
                userId: uid,
                onClick() {
                    cancelOutgoingFriendRequest(uid);
                },
            },
            uid,
        );
        profileSectionCleanups.set(uid, dispose);
    }
}

function isOutgoingFriendRequest(userId: string): boolean {
    return outgoing.has(userId) || stores.relationship(userId)?.type === OUTGOING_REQUEST;
}

function cancelOutgoingFriendRequest(userId: string): void {
    if (!isOutgoingFriendRequest(userId)) {
        native.showToast?.("No outgoing friend request found for this user.", "info");
        return;
    }
    if (inFlight.has(userId)) return;
    inFlight.add(userId);
    const label = outgoing.get(userId) ?? stores.user(userId)?.username ?? userId;
    RestAPI.del({ url: `/users/@me/relationships/${userId}` })
        .then(() => {
            outgoing.delete(userId);
            syncProfileSections();
            native.showToast?.(`Cancelled friend request to ${label}.`, "success");
        })
        .catch(() => native.showToast?.("Failed to cancel friend request.", "danger"))
        .finally(() => inFlight.delete(userId));
}

function updateRelationship(r: { id?: string; type?: number; user?: { username?: string } }): void {
    if (typeof r?.id !== "string") return;
    if (r.type === OUTGOING_REQUEST) {
        outgoing.set(r.id, r.user?.username ?? stores.user(r.id)?.username ?? r.id);
    } else {
        outgoing.delete(r.id);
    }
    syncProfileSections();
}

definePlugin({
    name: "CancelFriendRequest",
    description: "Adds a way to cancel outgoing friend requests from profiles.",
    authors: [{ name: "omaw", id: "1155026301791514655" }],
    tags: ["Utility"],

    start() {
        running = true;
        cleanups.splice(0).forEach(fn => fn());
        for (const navId of ["user-profile-overflow-menu", "user-context"] as const) {
            cleanups.push(
                ui.contextMenus.add(navId, {
                    id: "vc-cancel-outgoing-friend-request",
                    label: "Cancel Outgoing Friend Request",
                    icon: "icons/UserMinus.svg",
                    danger: true,
                    onClick(event) {
                        if (!event.userId) return;
                        cancelOutgoingFriendRequest(event.userId);
                    },
                }),
            );
        }
        syncProfileSections();
    },

    stop() {
        running = false;
        cleanups.splice(0).forEach(fn => fn());
        syncProfileSections();
        outgoing.clear();
        inFlight.clear();
    },

    gateway: {
        READY(data: { relationships?: { id?: string; type?: number; user?: { username?: string } }[]; users?: { id?: string; username?: string }[] }) {
            outgoing.clear();
            const names = new Map<string, string>();
            if (Array.isArray(data?.users)) {
                for (const u of data.users) {
                    if (typeof u?.id === "string" && typeof u?.username === "string") names.set(u.id, u.username);
                }
            }
            if (Array.isArray(data?.relationships)) {
                for (const r of data.relationships) {
                    if (r?.type === OUTGOING_REQUEST && typeof r.id === "string") {
                        outgoing.set(r.id, r.user?.username ?? names.get(r.id) ?? stores.user(r.id)?.username ?? r.id);
                    }
                }
            }
            syncProfileSections();
        },
        RELATIONSHIP_ADD(r: { id?: string; type?: number; user?: { username?: string } }) {
            updateRelationship(r);
        },
        RELATIONSHIP_UPDATE(r: { id?: string; type?: number; user?: { username?: string } }) {
            updateRelationship(r);
        },
        RELATIONSHIP_REMOVE(r: { id?: string }) {
            if (typeof r?.id === "string") {
                outgoing.delete(r.id);
                syncProfileSections();
            }
        },
    },

    commands: [
        {
            name: "cancelfriendrequest",
            description: "List or cancel outgoing friend requests",
            usage: "/cancelfriendrequest [userId|@mention|username]",
            execute(ctx) {
                const query = ctx.rawArgs.trim().replace(/^<@!?(\d+)>$/, "$1");
                if (!query) {
                    const list = [...outgoing.entries()].map(([id, name]) => `${name} (${id})`).join(", ");
                    native.showToast?.(list ? `Outgoing requests: ${list}` : "No outgoing friend requests.", "info");
                    return { cancel: true };
                }
                let targetId = isOutgoingFriendRequest(query) ? query : null;
                if (!targetId) {
                    const lower = query.toLowerCase();
                    for (const [id, name] of outgoing) {
                        if (name.toLowerCase() === lower) {
                            targetId = id;
                            break;
                        }
                    }
                }
                if (!targetId) {
                    native.showToast?.(`No outgoing friend request found for "${query}".`, "warning");
                    return { cancel: true };
                }
                cancelOutgoingFriendRequest(targetId);
                return { cancel: true };
            },
        },
    ],
});
