import { RestAPI } from "@api/RestAPI";
import { PresenceStore, UserStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

function isLink(url: unknown): url is string {
    return typeof url === "string" && /^https?:\/\//i.test(url) && URL.canParse(url);
}

function addStatusUrls(children: Equicord.ContextMenuChildren, { userId, applicationId, activityId }: Equicord.ContextMenuContext) {
    if (!userId) return;
    const activities = PresenceStore.getPresence(userId)?.activities
        ?? (userId === UserStore.getCurrentUser()?.id ? PresenceStore.getStatus()?.activities : undefined);
    if (!Array.isArray(activities)) return;
    const links: Equicord.ContextMenuChildItem[] = [];
    for (const activity of activities) {
        if (activityId && activity?.id !== activityId) continue;
        if (applicationId && activity?.application_id !== applicationId) continue;
        const urls = Array.isArray(activity?.metadata?.button_urls) ? activity.metadata.button_urls : [];
        const buttons = Array.isArray(activity?.buttons) ? activity.buttons : [];
        const path = [userId, activity?.session_id, activity?.id].every(id => typeof id === "string" && /^[\w-]+$/.test(id))
            ? `/users/${userId}/sessions/${activity.session_id}/activities/${activity.id}/metadata`
            : null;
        for (let index = 0; index < Math.max(urls.length, buttons.length); index++) {
            const button = buttons[index];
            const cached = urls[index] ?? button?.url;
            const name = typeof button === "string" ? button : button?.label;
            if (!isLink(cached) && (!path || !name)) continue;
            links.push({
                id: "copy-status-url-" + links.length,
                label: [activity.name, name || cached].filter(Boolean).join(" · "),
                async onClick() {
                    let url = cached;
                    if (!isLink(url) && path) {
                        const result = await RestAPI.get<{ button_urls?: string[]; }>({ url: path }).catch(() => null);
                        url = result?.body?.button_urls?.[index];
                    }
                    if (isLink(url) && copyToClipboard?.(url)) showToast?.("Copied URL", "success");
                    else showToast?.("Could not copy URL", "danger");
                },
            });
        }
    }
    if (!links.length) return;
    children.push([{
        id: "copy-status-url",
        label: "Copy Activity URL",
        ...(links.length === 1 ? { onClick: links[0].onClick } : { children: links }),
    }]);
}

definePlugin({
    name: "CopyStatusUrls",
    description: "Copy activity button URLs from the user or activity menu",
    tags: ["Activity", "Utility"],
    authors: [Devs.sadan],

    contextMenus: {
        "user-context": addStatusUrls,
        "activity-context": addStatusUrls,
    },
});
