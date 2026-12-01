/*
 * Vencord, a Discord client mod
 * Copyright (c) 2026 Vendicated and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { Link } from "@components/Link";
import { Paragraph } from "@components/Paragraph";
import { Devs } from "@utils/constants";
import { sendMessage } from "@utils/discord";
import { Logger } from "@utils/Logger";
import definePlugin, { PluginNative } from "@utils/types";
import { CloudUploadPlatform } from "@vencord/discord-types/enums";
import { ChannelStore, CloudUploader, ComponentDispatch, FluxDispatcher, PermissionsBits, PermissionStore, SelectedChannelStore, showToast } from "@webpack/common";

const Native = !IS_WEB ? VencordNative.pluginHelpers.HiCat as PluginNative<typeof import("./native")> : undefined;
const logger = new Logger("HiCat");
const greeting = /^(?:hi|hello|hey|hiya|howdy|heya|greetings|good\s+(?:morning|afternoon|evening)|yo|sup)(?:\s+(?:there|everyone|all|folks|guys|y['’]?all))?[.!?,\s]*$/i;
const farewell = /^(?:bye|bye\s*bye|goodbye|good\s*night|gn|farewell|see\s+(?:you|ya)(?:\s+(?:later|soon|tomorrow|around))?|catch\s+you\s+later|(?:talk|speak)\s+to\s+you\s+(?:later|soon)|take\s+care|later|cya|ttyl)[.!?,\s]*$/i;

export default definePlugin({
    name: "HiCat",
    description: "Replaces greetings and farewells with pictures (when possible).",
    authors: [Devs.eye4eye_imp],
    settingsAboutComponent: () => <Paragraph>
        Created by <Link href="https://github.com/eye4eye-imp">eye4eye-imp</Link>.
        Add JPG, PNG, GIF, WebP or AVIF pictures to ~/Deadbolt/src/deadboltplugins/hiCat/hi for greetings or ~/Deadbolt/src/deadboltplugins/hiCat/bye for farewells.
    </Paragraph>,
    async onBeforeMessageSend(channelId, message, options, props) {
        if (!Native || props.hasAttachments || props.hasStickers || options.command || options.scheduledTimestamp || options.alsoForwardToChannelId) return;

        const content = message.content.trim();
        const category = greeting.test(content) ? "hi" : farewell.test(content) ? "bye" : null;
        if (!category) return;

        const channel = ChannelStore.getChannel(channelId);
        if (!channel || (!channel.isPrivate() && !PermissionStore.can(PermissionsBits.ATTACH_FILES, channel))) return;

        const image = await Native.randomImage(category);
        if (!image.success) {
            showToast({ text: image.error, variant: "critical" });
            return;
        }

        if (!channel.isPrivate() && !PermissionStore.can(PermissionsBits.ATTACH_FILES, channel)) return;

        const bytes = Uint8Array.from(atob(image.data), character => character.charCodeAt(0));
        const file = new File([bytes], image.name, { type: image.type });
        const upload = new CloudUploader({ file, platform: CloudUploadPlatform.WEB }, channelId);

        try {
            await sendMessage(channelId, { ...message, content: "" }, false, {
                messageReference: options.messageReference,
                allowedMentions: options.allowedMentions && {
                    parse: options.allowedMentions.parse,
                    replied_user: options.allowedMentions.repliedUser
                },
                attachmentsToUpload: [upload]
            });
            if (SelectedChannelStore.getChannelId() === channelId) ComponentDispatch.dispatchToLastSubscribed("CLEAR_TEXT");
            if (options.messageReference) FluxDispatcher.dispatch({ type: "DELETE_PENDING_REPLY", channelId });
        } catch (error) {
            logger.error("Could not send a picture.", error);
            showToast({ text: "Could not send the picture. Your greeting is still in the composer.", variant: "critical" });
        }

        return { cancel: true };
    }
});
