import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import { RestAPI } from "@api/RestAPI";
import { ChannelStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel, showToast } from "@utils/native";
import { formatDateTime } from "@utils/text";
import definePlugin from "@utils/types";

import { DISCORD_EPOCH } from "../shared/snowflake";

const CATEGORY_AND_FORUMS = [4, 14, 15, 16];
const MONTHS = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const RELATIVE = /^(\d+)\s*(d|days?|w|weeks?|m|mo|months?|y|years?)(\s+ago)?$/;
const ISO = /^(\d{4})(?:[-/](\d{1,2})(?:[-/](\d{1,2})(?: (\d{1,2}):(\d{2}))?)?)?$/;
const DAY_FIRST = /^(\d{1,2}) ([a-z]{3,9}) (\d{4})$/;
const MONTH_FIRST = /^([a-z]{3,9})(?: (\d{1,2}),?)? (\d{4})$/;

function dateOf(year: number, month: number, day: number, hour = 0, minute = 0) {
    const date = new Date(year, month, day, hour, minute);
    return date.getMonth() === month && date.getDate() === day && date.getHours() === hour ? date.getTime() : null;
}

function parseDate(input: string) {
    const text = input.trim().toLowerCase();
    const now = new Date();
    const today = (days = 0, months = 0) => {
        const lastDay = new Date(now.getFullYear(), now.getMonth() - months + 1, 0).getDate();
        const time = new Date(now.getFullYear(), now.getMonth() - months, Math.min(now.getDate(), lastDay) - days).getTime();
        return Number.isNaN(time) ? null : time;
    };
    if (text === "today") return today();
    if (text === "yesterday") return today(1);

    const relative = RELATIVE.exec(text);
    if (relative) {
        const count = Number(relative[1]);
        switch (relative[2][0]) {
            case "d": return today(count);
            case "w": return today(count * 7);
            case "m": return today(0, count);
            default: return today(0, count * 12);
        }
    }

    const iso = ISO.exec(text);
    if (iso) return dateOf(Number(iso[1]), Number(iso[2] ?? 1) - 1, Number(iso[3] ?? 1), Number(iso[4] ?? 0), Number(iso[5] ?? 0));
    const monthOf = (name: string) => MONTHS.indexOf(name.slice(0, 3));
    const dayFirst = DAY_FIRST.exec(text);
    if (dayFirst) return dateOf(Number(dayFirst[3]), monthOf(dayFirst[2]), Number(dayFirst[1]));
    const monthFirst = MONTH_FIRST.exec(text);
    return monthFirst && dateOf(Number(monthFirst[3]), monthOf(monthFirst[1]), Number(monthFirst[2] ?? 1));
}

async function jumpToDate(channel: Record<string, any>, time: number) {
    if (time > Date.now()) {
        showToast?.("That date is still in the future.", "critical");
        return;
    }
    const after = String((BigInt(Math.max(time, Number(DISCORD_EPOCH))) - DISCORD_EPOCH) << 22n);
    try {
        const { body } = await RestAPI.get<{ id: string; }[]>({ url: `/channels/${channel.id}/messages`, query: { after, limit: 1 } });
        if (body.length) openChannel?.(channel.id, channel.guild_id, body[0].id);
        else showToast?.("There are no messages after that date.");
    } catch {
        showToast?.("Couldn't look up that date.", "critical");
    }
}

function openDateModal(channel: Record<string, any>) {
    let value = formatDateTime(Date.now()).slice(0, 10);
    const modal = openModal({
        title: "Jump to Date",
        size: "sm",
        body: {
            type: "stack",
            gap: 8,
            children: [
                { type: "text", text: "Opens this chat at the first messages sent on that day.", size: 14, color: "muted" },
                { type: "input", id: "jump-date", value, placeholder: "2024-05-31, yesterday or 3 weeks ago", action: "date" },
            ],
        },
        footer: [
            { label: "Cancel", action: "cancel", variant: "secondary" },
            { label: "Jump", action: "jump", variant: "primary" },
        ],
        onAction(action, input) {
            if (action === "date") {
                value = input ?? "";
                return;
            }
            const time = action === "jump" ? parseDate(value) : undefined;
            if (time === null) {
                showToast?.("I couldn't read that date.", "critical");
                return;
            }
            modal.close();
            if (time !== undefined) jumpToDate(channel, time);
        },
    });
}

const menu: Equicord.NavContextMenuPatchCallback = (children, { channelId }) => {
    const channel = channelId ? ChannelStore.getChannel(channelId) : undefined;
    if (!channel || CATEGORY_AND_FORUMS.includes(channel.type)) return;
    children.push({ id: "vc-jump-to-date", label: "Jump to Date", onClick: () => openDateModal(channel) });
};

definePlugin({
    name: "JumpToDate",
    description: "Jump to the messages a chat had on any day, from its right click menu or with /jumptodate.",
    tags: ["Chat", "Utility"],
    authors: [DeadboltDevs.K3],

    contextMenus: {
        "channel-context": menu,
        "thread-context": menu,
        "gdm-context": menu,
        "user-context"(children, context) {
            if (context.channelId && ChannelStore.getChannel(context.channelId)?.type === 1) menu(children, context);
        },
    },

    commands: [{
        name: "jumptodate",
        description: "Jump to the messages this chat had on a given day.",
        inputType: ApplicationCommandInputType.BUILT_IN,
        options: [{
            name: "date",
            description: "A date like 2024-05-31, May 31 2024, yesterday or 3 weeks ago.",
            type: ApplicationCommandOptionType.STRING,
            required: true,
        }],
        async execute(args, ctx) {
            const time = parseDate(findOption(args, "date", ""));
            if (time === null) {
                sendBotMessage(ctx.channel.id, { content: "I couldn't read that date. Try 2024-05-31, May 31 2024, yesterday or 3 weeks ago." });
                return;
            }
            await jumpToDate(ChannelStore.getChannel(ctx.channel.id) ?? ctx.channel, time);
        },
    }],
});
