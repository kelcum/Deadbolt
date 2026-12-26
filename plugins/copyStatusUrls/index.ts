import type { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { RestAPI } from "@api/RestAPI";
import { PresenceStore, UserStore } from "@api/Stores";
import { addSurfacePropsProvider } from "@api/SurfaceClasses";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

function isLink(url: unknown): url is string {
    return typeof url === "string" && /^https?:\/\//i.test(url) && URL.canParse(url);
}

let removeProvider: (() => void) | undefined;

function activityButtons(userId: string, activity: Record<string, any>) {
    const urls = Array.isArray(activity.metadata?.button_urls) ? activity.metadata.button_urls : [];
    const buttons = Array.isArray(activity.buttons) ? activity.buttons : [];
    const path = [userId, activity.session_id, activity.id].every(id => typeof id === "string" && /^[\w-]+$/.test(id))
        ? `/users/${userId}/sessions/${activity.session_id}/activities/${activity.id}/metadata`
        : null;
    return Array.from({ length: Math.max(urls.length, buttons.length) }, (_, index) => {
        const button = buttons[index];
        const cached = isLink(urls[index]) ? urls[index] : button?.url;
        const name = typeof button === "string" ? button : button?.label;
        if (!isLink(cached) && (!path || !name)) return null;
        return {
            label: [activity.name, name || cached].filter(Boolean).join(" · "),
            async onClick() {
                let url = cached;
                if (!isLink(url) && path) {
                    const result = await RestAPI.get<{ button_urls?: string[]; }>({ url: path }).catch(() => null);
                    url = result?.body?.button_urls?.[index];
                }
                if (!removeProvider) return;
                if (isLink(url) && copyToClipboard?.(url)) showToast?.("Copied URL", "success");
                else showToast?.("Could not copy URL", "danger");
            },
        };
    });
}

function addStatusUrls(children: Equicord.ContextMenuChildren, { userId, applicationId, activityId }: Equicord.ContextMenuContext) {
    if (!userId && activityId) userId = PresenceStore.getPresenceByActivity(activityId)?.user_id;
    if (!userId) return;
    const activities = PresenceStore.getPresence(userId)?.activities
        ?? (userId === UserStore.getCurrentUser()?.id ? PresenceStore.getStatus()?.activities : undefined);
    if (!Array.isArray(activities)) return;
    const links: Equicord.ContextMenuChildItem[] = [];
    for (const activity of activities) {
        if (!activity) continue;
        if (activityId && activity.id !== activityId) continue;
        if (applicationId && activity.application_id !== applicationId) continue;
        for (const button of activityButtons(userId, activity)) {
            if (button) links.push({ id: "copy-status-url-" + links.length, ...button });
        }
    }
    if (!links.length) return;
    children.push([{
        id: "copy-status-url",
        label: "Copy Activity URL",
        ...(links.length === 1 ? { onClick: links[0].onClick } : { children: links }),
    }]);
}

interface Activity {
    name?: string;
    buttons?: (string | { label?: string; url?: string; })[];
    metadata?: { button_urls?: string[]; };
}

function activityLinks(userId: string) {
    const activities: Activity[] = PresenceStore.getPresence(userId)?.activities ?? [];
    const links: { id: string; label: string; url: string; }[] = [];
    for (const [index, activity] of activities.entries()) {
        if (!Array.isArray(activity.buttons)) continue;
        for (const [position, button] of activity.buttons.entries()) {
            const title = typeof button === "string" ? button : button?.label;
            const url = activity.metadata?.button_urls?.[position] ?? (typeof button === "object" && button?.url);
            if (!title || typeof url !== "string" || !/^https?:\/\//i.test(url)) continue;
            try {
                const parsed = new URL(url);
                if (parsed.username || parsed.password) continue;
            } catch {
                continue;
            }
            const label = activity.name ? activity.name + " · " + title : title;
            links.push({ id: "activity-link-" + index + "-" + position, label, url });
        }
    }
    return links;
}

const patch: NavContextMenuPatchCallback = (children, { userId }) => {
    if (!userId) return;
    const links = activityLinks(userId);
    if (!links.length) return;
    children.push({
        id: "copy-status-urls",
        label: "Copy Activity Link",
        children: links.map(({ id, label, url }) => ({
            id, label,
            onClick() {
                if (!activityLinks(userId).some(link => link.id === id && link.url === url)) {
                    showToast?.("Activity changed. Reopen the menu.", "warning");
                    return;
                }
                const copied = copyToClipboard?.(url);
                showToast?.(copied ? "Copied URL" : "Could not copy URL", copied ? "success" : "danger");
            },
        })),
    });
};

definePlugin({
    name: "CopyStatusUrls",
    description: "Right-click an activity button or use the user menu to copy its URL",
    tags: ["Activity", "Utility"],
    authors: [Devs.sadan],

    contextMenus: {
        "user-profile-actions": patch,
        "user-context": addStatusUrls,
        "activity-context": addStatusUrls,
    },

    start() {
        removeProvider = addSurfacePropsProvider("base", () => ({
            onMouseDownCapture(event) {
                if (event.button !== 2) return;
                for (const element of event.composedPath()) {
                    const match = /(?:^|\.k)activity-button-([\w:-]+)-(\d+)(?:\.|$)/.exec(element.nativeId ?? "");
                    if (!match) continue;
                    const { left, top, right, bottom } = element.getBoundingClientRect();
                    if (event.clientX < left || event.clientX >= right || event.clientY < top || event.clientY >= bottom) continue;
                    const presence = PresenceStore.getPresenceByActivity(match[1]);
                    if (!presence?.user_id || !Array.isArray(presence.activities)) return;
                    const activities = presence.activities.filter(activity => activity?.id === match[1]);
                    if (activities.length !== 1) return;
                    const button = activityButtons(presence.user_id, activities[0])[Number(match[2])];
                    if (!button) return;
                    event.preventDefault();
                    event.stopPropagation();
                    void button.onClick();
                    return;
                }
            },
        }));
    },

    stop() {
        removeProvider?.();
        removeProvider = undefined;
    },
});
