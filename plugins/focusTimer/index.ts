import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import { showNotification } from "@api/Notifications";
import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

let timer: ReturnType<typeof setTimeout> | undefined;
let ticker: ReturnType<typeof setInterval> | undefined;
let end = 0;
let owner: string | undefined;
let modal: Equicord.CustomModalHandle | undefined;

function cancel() {
    clearTimeout(timer);
    timer = undefined;
    end = 0;
}

function startTimer(minutes: number) {
    cancel();
    owner = UserStore.getCurrentUser()?.id;
    end = Date.now() + minutes * 60_000;
    timer = setTimeout(() => {
        cancel();
        showNotification({ title: "Focus timer", body: "Your timer is complete.", noPersist: true });
    }, minutes * 60_000);
}

const validMinutes = (minutes: number) => Number.isInteger(minutes) && minutes >= 1 && minutes <= 240;

function openPanel() {
    modal?.close();
    let minutes = "25";
    const body = (): Equicord.UiNode => {
        const seconds = Math.ceil(Math.max(0, end - Date.now()) / 1000);
        const pad = (value: number) => String(value).padStart(2, "0");
        return {
            type: "stack",
            gap: 14,
            children: [
                { type: "text", text: `${pad(Math.floor(seconds / 60))}:${pad(seconds % 60)}`, size: 32, weight: 600 },
                { type: "text", text: seconds ? "Timer running" : "Ready to start", size: 14, color: "muted" },
                { type: "row", gap: 8, children: [5, 25, 60].map(length => ({ type: "button", id: `focus-${length}`, label: `${length} min`, action: `start:${length}` })) },
                { type: "input", id: "focus-minutes", value: minutes, placeholder: "Minutes", action: "minutes" },
            ],
        };
    };
    const refresh = () => { modal?.update({ body: body() }); };
    modal = openModal({
        title: "Focus timer",
        size: "sm",
        body: body(),
        footer: [
            { label: "Stop", action: "stop", variant: "secondary" },
            { label: "Start", action: "start", variant: "primary" },
        ],
        onAction(action, value) {
            if (action === "minutes") {
                minutes = value ?? "";
                return;
            }
            if (action === "stop") {
                cancel();
            } else {
                const length = Number(action.split(":")[1] ?? minutes);
                if (!validMinutes(length)) {
                    showToast?.("Choose 1 to 240 minutes.", "critical");
                    return;
                }
                startTimer(length);
            }
            refresh();
        },
        onClose() {
            clearInterval(ticker);
            modal = undefined;
        },
    });
    clearInterval(ticker);
    ticker = setInterval(refresh, 1000);
}

definePlugin({
    name: "FocusTimer",
    description: "Set a timer for studying, working or taking a break.",
    authors: [DeadboltDevs.Zot],
    tags: ["Utility", "Notifications"],
    headerBarButton: {
        icon: "icons/Timer.svg",
        render: () => ({ icon: "icons/Timer.svg", label: "Focus timer", tooltip: "Focus timer", active: timer !== undefined, onClick: openPanel }),
    },
    toolboxActions: { "Focus timer": openPanel },
    gateway: {
        READY({ user }: { user: { id: string; }; }) {
            if (user.id !== owner) cancel();
        },
    },
    stop() {
        cancel();
        modal?.close();
        clearInterval(ticker);
    },
    commands: [{
        name: "dbfocus",
        description: "Start, inspect or cancel a focus timer.",
        inputType: ApplicationCommandInputType.BUILT_IN,
        options: [
            { name: "action", description: "Choose an action.", type: ApplicationCommandOptionType.STRING, required: true, choices: ["start", "status", "cancel"].map(name => ({ name, label: name, value: name })) },
            { name: "minutes", description: "Timer length in minutes.", type: ApplicationCommandOptionType.INTEGER },
        ],
        execute(opts, ctx) {
            const reply = (content: string) => { sendBotMessage(ctx.channel.id, { content }); };
            const action = findOption<string>(opts, "action", "status");
            if (action === "cancel") {
                cancel();
                return reply("Focus timer cancelled.");
            }
            if (action === "status") return reply(timer === undefined ? "No active focus timer." : `Focus timer ends <t:${Math.floor(end / 1000)}:R>.`);
            const minutes = Number(findOption(opts, "minutes", 25));
            if (!validMinutes(minutes)) return reply("Choose 1 to 240 minutes.");
            startTimer(minutes);
            return reply(`Focus timer started for ${minutes} minutes.`);
        },
    }],
});
