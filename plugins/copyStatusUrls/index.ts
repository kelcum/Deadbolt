import { PresenceStore, UserStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

function addStatusUrls(children: Equicord.ContextMenuChildren, { userId, applicationId, activityId }: Equicord.ContextMenuContext) {
    if (!userId) return;
    const activities = PresenceStore.getPresence(userId)?.activities
        ?? (userId === UserStore.getCurrentUser()?.id ? PresenceStore.getStatus()?.activities : undefined);
    if (!Array.isArray(activities)) return;
    const links: Equicord.ContextMenuChildItem[] = [];
    for (const activity of activities) {
        if (activityId && activity?.id !== activityId) continue;
        if (applicationId && activity?.application_id !== applicationId) continue;
        const urls = activity?.metadata?.button_urls;
        if (!Array.isArray(urls)) continue;
        for (const [index, url] of urls.entries()) {
            if (typeof url !== "string" || !/^https?:\/\//i.test(url) || !URL.canParse(url)) continue;
            const button = activity.buttons?.[index];
            const name = typeof button === "string" ? button : button?.label;
            links.push({
                id: "copy-status-url-" + links.length,
                label: [activity.name, name || url].filter(Boolean).join(" · "),
                onClick() {
                    if (copyToClipboard?.(url)) showToast?.("Copied URL", "success");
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
