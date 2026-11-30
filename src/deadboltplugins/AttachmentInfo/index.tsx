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
import type { Message } from "@vencord/discord-types";

const cl = classNameFactory("vc-attachmentinfo-");

function formatBytes(bytes: number) {
    if (bytes < 1024) return `${bytes} B`;
    const units = ["KB", "MB", "GB"];
    let value = bytes / 1024;
    let unit = 0;
    while (value >= 1024 && unit < units.length - 1) {
        value /= 1024;
        unit++;
    }
    return `${value < 10 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`;
}

function Info({ message }: { message: Message; }) {
    const media = message.attachments.filter(a => a.width && a.height);
    if (!media.length) return null;

    return (
        <div className={cl("list")}>
            {media.map(a => {
                const type = a.filename.includes(".") ? a.filename.split(".").pop()?.toUpperCase() : null;
                const parts = [`${a.width} × ${a.height}`, formatBytes(a.size), type];
                return <div key={a.id}>{media.length > 1 ? `${a.filename} · ` : ""}{parts.filter(Boolean).join(" · ")}</div>;
            })}
        </div>
    );
}

const SafeInfo = ErrorBoundary.wrap(Info, { noop: true });

export default definePlugin({
    name: "AttachmentInfo",
    description: "Shows the resolution, file size and type of images and videos under the message.",
    tags: ["Media"],
    authors: [Devs.K3],

    renderMessageAccessory: props => props.isMessageSnapshot ? null : <SafeInfo message={props.message} />
});
