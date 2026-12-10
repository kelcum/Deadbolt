const { definePlugin, ui, stores, messages, native, RestAPI } = equicord;

const URL_RE = /https?:\/\/[^\s<>()]+/g;
const cleanups: (() => void)[] = [];

function cleanExtractedUrl(raw: string): string {
    return raw.replace(/[.,!?;:'"]+$/, "");
}

async function extractStatusUrls(userId: string): Promise<string[]> {
    const presence = stores.presence(userId);
    const presenceActivities: Record<string, any>[] = Array.isArray(presence?.activities) ? presence.activities : [];
    const activities: Record<string, any>[] =
        presenceActivities.length > 0
            ? presenceActivities
            : (String(stores.me()?.id ?? "") === String(userId) && Array.isArray(stores.status()?.activities)
                ? stores.status().activities
                : []);

    const urls = new Set<string>();
    const buttonUrls = new Set<string>();
    for (const activity of activities) {
        if (!activity || typeof activity !== "object") continue;
        let metadata = activity.metadata;
        if (!metadata?.button_urls && activity.buttons?.length && activity.session_id && activity.application_id) {
            const session = encodeURIComponent(String(activity.session_id));
            const application = encodeURIComponent(String(activity.application_id));
            const response = await RestAPI.get({
                url: `/users/${userId}/sessions/${session}/activities/${application}/metadata`,
            }).catch(() => undefined);
            metadata = response?.body;
        }
        if (Array.isArray(metadata?.button_urls)) {
            for (const url of metadata.button_urls) {
                if (typeof url === "string" && url) buttonUrls.add(url);
            }
        }
        if (Array.isArray(activity.buttons)) {
            for (const btn of activity.buttons) {
                if (btn && typeof btn === "object" && typeof btn.url === "string" && /^https?:\/\//i.test(btn.url)) {
                    buttonUrls.add(btn.url);
                }
            }
        }
        if (typeof activity.url === "string" && /^https?:\/\//i.test(activity.url)) {
            urls.add(activity.url);
        }
        for (const field of [activity.state, activity.details]) {
            if (typeof field !== "string" || !field) continue;
            for (const raw of field.match(URL_RE) ?? []) {
                const cleaned = cleanExtractedUrl(raw);
                if (cleaned) urls.add(cleaned);
            }
        }
    }
    return [...buttonUrls, ...Array.from(urls).filter(url => !buttonUrls.has(url))];
}

definePlugin({
    name: "CopyStatusUrls",
    description: "Copy the users status url when you right-click it",
    tags: ["Activity", "Utility"],
    authors: [{ name: "sadan", id: "521819891141967883" }],

    start() {
        for (const navId of ["user-context", "user-profile-actions"]) {
            cleanups.push(
                ui.contextMenus.add(navId, {
                    icon: "icons/Link.svg",
                    id: "vc-copy-status-url",
                    label: "Copy Status URL",
                    async onClick(event) {
                        const userId = event.userId;
                        const urls = userId ? await extractStatusUrls(userId) : [];
                        if (!urls.length) {
                            native.showToast?.("CopyStatusUrls: no URLs in user status", "info");
                            return;
                        }
                        if (native.copyToClipboard?.(urls[0])) {
                            native.showToast?.("Copied URL", "success");
                        } else {
                            native.showToast?.("Error copying URL", "danger");
                        }
                    },
                }),
            );
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "statusurls",
            description: "Extract and copy URLs from a user's custom status or activities",
            usage: "/statusurls [userId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /statusurls <userId>");
                    return { cancel: true };
                }
                void extractStatusUrls(userId)
                    .then(urls => {
                        if (!urls.length) {
                            messages.sendBotMessage(ctx.channelId, `No URLs found in status for ${userId}.`);
                            return;
                        }
                        if (native.copyToClipboard?.(urls.join("\n"))) {
                            messages.sendBotMessage(ctx.channelId, `Copied ${urls.length} status URL(s): ${urls.join(", ")}`);
                        }
                    })
                    .catch(() => messages.sendBotMessage(ctx.channelId, "Could not load the user's activity URLs."));
                return { cancel: true };
            },
        },
    ],
});
