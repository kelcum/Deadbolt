import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const SCHEDULED = 1;
const ACTIVE = 2;
const PAUSE = 1000;
const FRESH = 5 * 60_000;
const REPEATS = ["Repeats yearly", "Repeats monthly", "Repeats weekly", "Repeats daily"];
const WEEKDAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

const settings = definePluginSettings({
    daysAhead: {
        type: OptionType.SLIDER,
        description: "How many days ahead the calendar shows.",
        markers: [7, 14, 30, 60, 90],
        default: 30,
    },
});

const cache = new Map<string, { at: number; events: Record<string, any>[]; }>();
let close: (() => void) | undefined;

function outdate({ guild_id }: { guild_id: string; }) {
    const entry = cache.get(guild_id);
    if (entry) entry.at = 0;
}

const sleep = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms));
const stamp = (value: string, style: string) => `<t:${Math.floor(Date.parse(value) / 1000)}:${style}>`;

function dayLabel(value: string) {
    const day = new Date(value);
    const diff = Math.round((new Date(value).setHours(0, 0, 0, 0) - new Date().setHours(0, 0, 0, 0)) / 86_400_000);
    if (diff <= 0) return "Today";
    if (diff === 1) return "Tomorrow";
    return diff < 7 ? WEEKDAYS[day.getDay()] : `${WEEKDAYS[day.getDay()]}, ${MONTHS[day.getMonth()]} ${day.getDate()}`;
}

function time({ status, scheduled_start_time: start, scheduled_end_time: end }: Record<string, any>) {
    if (status === ACTIVE) return end ? `Until ${stamp(end, "t")}` : `Started ${stamp(start, "R")}`;
    if (!end) return stamp(start, "t");
    return `${stamp(start, "t")} to ${stamp(end, new Date(start).toDateString() === new Date(end).toDateString() ? "t" : "f")}`;
}

const place = (event: Record<string, any>) => event.entity_metadata?.location || (event.channel_id ? ChannelStore.getChannel(event.channel_id)?.name : undefined);

function openCalendar() {
    close?.();
    const guilds: Record<string, any>[] = GuildStore.getGuilds();
    let done = 0;
    let failed = 0;
    let selected: Record<string, any> | undefined;

    function upcoming() {
        const until = new Date().setHours(23, 59, 59, 999) + settings.store.daysAhead * 86_400_000;
        return guilds
            .flatMap(g => cache.get(g.id)?.events ?? [])
            .filter(e => e.status === ACTIVE || (e.status === SCHEDULED && Date.parse(e.scheduled_start_time) <= until))
            .sort((a, b) => b.status - a.status || Date.parse(a.scheduled_start_time) - Date.parse(b.scheduled_start_time));
    }

    function list(): Equicord.UiNode[] {
        const events = upcoming();
        const nodes: Equicord.UiNode[] = [];
        let last = "";
        for (const event of events) {
            const day = event.status === ACTIVE ? "Happening now" : dayLabel(event.scheduled_start_time);
            if (day !== last) nodes.push({ type: "text", text: (last = day).toUpperCase(), size: 12, weight: 700, color: "muted" });
            const guild = guilds.find(g => g.id === event.guild_id);
            const details = [guild?.name, place(event), REPEATS[event.recurrence_rule?.frequency]].filter(Boolean).join(" · ");
            nodes.push({
                type: "row",
                gap: 12,
                align: "center",
                padding: 8,
                radius: 8,
                action: `event:${event.id}`,
                children: [
                    { type: "avatar", name: guild?.name, src: guild?.icon ? `https://cdn.discordapp.com/icons/${guild.id}/${guild.icon}.png?size=64` : undefined, size: 40 },
                    {
                        type: "stack",
                        gap: 2,
                        flexGrow: 1,
                        children: [
                            { type: "markdown", text: time(event), size: 12, weight: 600, color: event.status === ACTIVE ? "positive" : "muted" },
                            { type: "text", text: event.name, weight: 600 },
                            ...(details ? [{ type: "text" as const, text: details, size: 13, color: "muted" }] : []),
                        ],
                    },
                ],
            });
        }
        if (!nodes.length && done === guilds.length) nodes.push({ type: "text", text: "None of your servers have events coming up.", color: "muted" });
        return nodes;
    }

    function detail(event: Record<string, any>): Equicord.UiNode[] {
        const where = place(event);
        return [
            { type: "text", text: event.name, size: 18, weight: 700 },
            { type: "markdown", text: `${stamp(event.scheduled_start_time, "F")}${event.scheduled_end_time ? ` to ${stamp(event.scheduled_end_time, "F")}` : ""}` },
            { type: "text", text: [guilds.find(g => g.id === event.guild_id)?.name, where, REPEATS[event.recurrence_rule?.frequency]].filter(Boolean).join(" · "), color: "muted" },
            ...(event.description ? [{ type: "markdown" as const, text: event.description }] : []),
        ];
    }

    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 10,
        children: selected ? detail(selected) : [
            { type: "text", text: `Scheduled events in all your servers for the next ${settings.store.daysAhead} days. Click one to see its details.`, size: 14, color: "muted" },
            ...(done < guilds.length ? [{ type: "text" as const, text: `Checked ${done} of ${guilds.length} servers...`, size: 12, color: "muted" }] : []),
            ...(failed ? [{ type: "text" as const, text: `Could not load events from ${failed} ${failed === 1 ? "server" : "servers"}.`, size: 12, color: "danger" }] : []),
            { type: "scroll", id: "events-list", maxHeight: 460, gap: 6, children: list() },
        ],
    });

    const footer = (): Equicord.CustomModalFooterButton[] => [
        ...(selected ? [{ label: "Back", action: "back", variant: "secondary" as const }, { label: "Copy link", action: "copy", variant: "secondary" as const }] : []),
        { label: "Close", action: "close", variant: "primary" },
    ];

    const view = openModal({
        title: "Events",
        size: "md",
        body: body(),
        footer: footer(),
        onClose: () => close = undefined,
        onAction(action) {
            if (action === "close") return close?.();
            if (action === "copy") {
                if (copyToClipboard?.(`https://discord.com/events/${selected?.guild_id}/${selected?.id}`)) showToast?.("Link copied.", "success");
                return;
            }
            selected = action === "back" ? undefined : upcoming().find(e => `event:${e.id}` === action);
            view.update({ body: body(), footer: footer() });
        },
    });

    const shut = () => {
        close = undefined;
        view.close();
    };
    close = shut;

    (async () => {
        for (const { id } of guilds) {
            if (close !== shut) return;
            if (Date.now() - (cache.get(id)?.at ?? 0) >= FRESH) {
                try {
                    const { body: events } = await RestAPI.get({ url: `/guilds/${id}/scheduled-events` });
                    cache.set(id, { at: Date.now(), events });
                } catch (error: any) {
                    failed++;
                    await sleep((error?.body?.retry_after ?? 0) * 1000);
                }
                done++;
                if (close !== shut) return;
                if (!selected) view.update({ body: body() });
                await sleep(PAUSE);
            } else done++;
        }
        if (!selected) view.update({ body: body() });
    })();
}

definePlugin({
    name: "EventsCalendar",
    description: "Lists the scheduled events from all your servers by date in one place, behind a button in the top bar.",
    tags: ["Servers", "Utility"],
    authors: [DeadboltDevs.K3],
    settings,

    headerBarButton: {
        icon: "icons/Calendar.svg",
        render: () => ({ icon: "icons/Calendar.svg", label: "Events", tooltip: "Events", onClick: openCalendar }),
    },

    gateway: {
        READY: () => cache.clear(),
        GUILD_SCHEDULED_EVENT_CREATE: outdate,
        GUILD_SCHEDULED_EVENT_UPDATE: outdate,
        GUILD_SCHEDULED_EVENT_DELETE: outdate,
    },

    stop() {
        close?.();
        cache.clear();
    },
});
