/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";
import { Message } from "@vencord/discord-types";

const ID = "data-vc-replyhighlight-id";
const REF = "data-vc-replyhighlight-ref";
const LOOK = "box-shadow:inset 3px 0 0 var(--brand-500);background:color-mix(in srgb,var(--brand-500) 10%,transparent)";

let style: HTMLStyleElement | undefined;
let hovered: string | null = null;

function show(id: string | null, ref: string | undefined) {
    if (hovered === id) return;
    hovered = id;
    style ??= document.head.appendChild(document.createElement("style"));
    const targets = id ? [`[${REF}="${id}"]`, ...ref ? [`[${ID}="${ref}"]`] : []] : [];
    style.textContent = targets.length ? `${targets.join(",")}{${LOOK}}` : "";
}

export default definePlugin({
    name: "ReplyHighlight",
    description: "Hover a message to highlight the message it replies to and every reply to it.",
    tags: ["Chat"],
    authors: [Devs.K3],

    patches: [
        {
            find: "Message must not be a thread starter message",
            replacement: {
                match: /"aria-setsize":-1,(?=.{0,150}?#{intl::MESSAGE_A11Y_ROLE_DESCRIPTION})/,
                replace: "...$self.messageProps(arguments[0].message),$&"
            }
        }
    ],

    messageProps(message: Message) {
        const ref = message.messageReference?.message_id;
        return {
            [ID]: message.id,
            [REF]: ref,
            onMouseEnter: () => show(message.id, ref),
            onMouseLeave: () => show(null, undefined)
        };
    },

    stop() {
        style?.remove();
        style = undefined;
        hovered = null;
    }
});
