import { PresenceStore, UserStore } from "@api/Stores";

export function getApplicationId(activityName: string, tagging: string): string | null {
    if (tagging === "never") return null;

    const me = UserStore.getCurrentUser();
    const presenceActivities = me?.id ? PresenceStore.getPresence(String(me.id))?.activities : undefined;
    const rawActivities: any[] = Array.isArray(presenceActivities) && presenceActivities.length
        ? presenceActivities
        : (PresenceStore.getStatus()?.activities ?? []);

    const validActivities = rawActivities.filter(
        activity => activity && activity.type === 0 && activity.application_id != null,
    );
    if (!validActivities.length) return null;

    const splitName = activityName.trim().split(/\s+/).filter(Boolean);
    if (splitName.length > 0) {
        const first = splitName[0];
        const last = splitName[splitName.length - 1];
        const matchedActivities = validActivities.filter(
            activity => typeof activity.name === "string" && (activity.name.endsWith(last) || activity.name.startsWith(first)),
        );
        if (matchedActivities.length > 0) {
            return String(matchedActivities[0].application_id);
        }
    }

    if (tagging === "always") {
        return validActivities[0]?.application_id != null ? String(validActivities[0].application_id) : null;
    }

    return null;
}
