import { definePluginSettings } from "@api/Settings";
import { EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    inviteDuration: {
        type: OptionType.SELECT,
        description: "Invite Duration",
        options: [
            { label: "30 minutes", value: 1800 },
            { label: "1 hour", value: 3600 },
            { label: "6 hours", value: 21600 },
            { label: "12 hours", value: 43200 },
            { label: "1 day", value: 86400 },
            { label: "7 days", value: 604800 },
            { label: "Forever", value: 0, default: true },
        ],
    },
    maxUses: {
        type: OptionType.SELECT,
        description: "Invite Use Count",
        options: [
            { label: "Infinite", value: 0, default: true },
            { label: "1", value: 1 },
            { label: "5", value: 5 },
            { label: "10", value: 10 },
            { label: "25", value: 25 },
            { label: "50", value: 50 },
            { label: "100", value: 100 },
        ],
    },
    temporaryMembership: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Temporary Membership",
    },
});

definePlugin({
    name: "InviteDefaults",
    description: "Allows you to edit the default values when creating server invites.",
    authors: [EquicordDevs.VillainsRule],
    tags: ["Servers"],
    settings,

    onBeforeRestRequest(req) {
        if (req.method !== "POST" || !/^\/channels\/\d+\/invites(?:\?|$)/.test(req.url)) return;
        req.body ??= {};
        const body = req.body;
        if (typeof body !== "object" || Array.isArray(body)) return;
        if (body.target_type != null || body.target_user_id != null || body.target_application_id != null
            || body.guild_scheduled_event_id != null || body.flags) return;
        const defaults = body.max_age === 604800 && body.max_uses === 0 && body.temporary === false;
        if (defaults || body.max_age == null) body.max_age = Number(settings.store.inviteDuration);
        if (defaults || body.max_uses == null) body.max_uses = Number(settings.store.maxUses);
        if (defaults || body.temporary == null) body.temporary = Boolean(settings.store.temporaryMembership);
    },
});
