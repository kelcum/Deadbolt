import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { setHighlightWords } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    words: {
        type: OptionType.STRING,
        description: "Words or names to highlight in chat, separated by commas.",
        default: "",
        onChange: apply
    },
    myName: {
        type: OptionType.BOOLEAN,
        description: "Also highlight your own username and display name when people write them without pinging you.",
        default: true,
        onChange: apply
    },
    wholeWords: {
        type: OptionType.BOOLEAN,
        description: "Only highlight whole words, so cat does not light up inside category.",
        default: true,
        onChange: apply
    },
    caseSensitive: {
        type: OptionType.BOOLEAN,
        description: "Match upper and lower case exactly.",
        default: false,
        onChange: apply
    }
});

function apply() {
    const { words, myName, wholeWords, caseSensitive } = settings.store;
    const me = myName ? UserStore.getCurrentUser() : undefined;
    const list = [...words.split(","), me?.username, me?.global_name].filter((word): word is string => !!word?.trim());
    setHighlightWords?.({ words: list, wholeWords, caseSensitive });
}

definePlugin({
    name: "HighlightWords",
    description: "Marks words or names you pick wherever they show up in chat, without pinging or notifying you. Messages already on screen change when you open the channel again.",
    tags: ["Chat", "Appearance"],
    authors: [DeadboltDevs.K3],
    settings,

    gateway: {
        READY: apply,
        USER_UPDATE: apply
    },

    start: apply,

    stop() {
        setHighlightWords?.({ words: [], wholeWords: true, caseSensitive: false });
    }
});
