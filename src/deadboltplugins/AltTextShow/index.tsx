/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import ErrorBoundary from "@components/ErrorBoundary";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import definePlugin from "@utils/types";
import { Message } from "@vencord/discord-types";

const cl = classNameFactory("vc-alttextshow-");

function AltText({ message }: { message: Message; }) {
    const described = message.attachments.filter(a => a.description?.trim());
    if (!described.length) return null;

    return (
        <div className={cl("list")}>
            {described.map(a => (
                <div key={a.id} className={cl("row")}>
                    <span className={cl("label")}>{described.length > 1 ? a.filename : "Alt text"}</span>
                    {a.description}
                </div>
            ))}
        </div>
    );
}

const SafeAltText = ErrorBoundary.wrap(AltText, { noop: true });

export default definePlugin({
    name: "AltTextShow",
    description: "Shows the alt text people add to images and videos right under the message, so you don't have to hover to read it.",
    tags: ["Accessibility", "Media"],
    authors: [Devs.K3],

    renderMessageAccessory: props => props.isMessageSnapshot ? null : <SafeAltText message={props.message} />
});
