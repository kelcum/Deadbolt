/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";
import { Alerts } from "@webpack/common";

const KEY_PATTERNS = [
    /-----BEGIN [A-Z ]*PRIVATE KEY-----/,
    /\b[\w-]{24,28}\.[\w-]{6}\.[\w-]{27,40}\b/,
    /\b(?:sk|rk)-[\w-]{20,}\b/,
    /\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{36}\b|\bgithub_pat_\w{60,}\b/,
    /\bAKIA[0-9A-Z]{16}\b/,
    /\bxox[abprs]-[\w-]{10,}\b/,
    /\bAIza[\w-]{35}\b/
];

function luhn(digits: string) {
    let sum = 0;
    for (let i = 0; i < digits.length; i++) {
        let d = Number(digits[digits.length - 1 - i]);
        if (i % 2) d = d * 2 > 9 ? d * 2 - 9 : d * 2;
        sum += d;
    }
    return sum % 10 === 0;
}

function validIban(raw: string) {
    const iban = raw.replace(/\s/g, "");
    if (iban.length < 15 || iban.length > 34) return false;
    const moved = (iban.slice(4) + iban.slice(0, 4)).replace(/[A-Z]/g, c => String(c.charCodeAt(0) - 55));
    let rest = 0;
    for (const ch of moved) rest = (rest * 10 + Number(ch)) % 97;
    return rest === 1;
}

function findSecret(text: string) {
    if (KEY_PATTERNS.some(p => p.test(text))) return "an API key, token or private key";
    for (const [match] of text.matchAll(/\b\d(?:[ -]?\d){12,18}\b/g)) {
        const digits = match.replace(/\D/g, "");
        if (/^[2-6]/.test(digits) && luhn(digits)) return "a payment card number";
    }
    for (const [match] of text.matchAll(/\b[A-Z]{2}\d{2}(?: ?[A-Z0-9]{4}){2,7}(?: ?[A-Z0-9]{1,4})?\b/g))
        if (validIban(match)) return "a bank account number (IBAN)";
    return null;
}

function onPaste(e: ClipboardEvent) {
    if (!(e.target instanceof HTMLElement) || !e.target.closest('[data-slate-editor="true"]')) return;
    const what = findSecret(e.clipboardData?.getData("text/plain") ?? "");
    if (!what) return;
    Alerts.show({
        title: "Check what you pasted",
        body: `This looks like ${what}. Make sure you really want to share it before you send the message.`,
        confirmText: "Got it"
    });
}

export default definePlugin({
    name: "PasteSecretCheck",
    description: "Warns you right after you paste something into a message box that looks like an API key, token, card number or IBAN.",
    tags: ["Privacy", "Utility"],
    authors: [Devs.K3],

    start() {
        document.addEventListener("paste", onPaste, true);
    },

    stop() {
        document.removeEventListener("paste", onPaste, true);
    }
});
