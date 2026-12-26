#!/bin/sh
# Vencord, a Discord client mod
# Copyright (c) 2026 Vendicated and contributors
# SPDX-License-Identifier: GPL-3.0-or-later

set -eu

cd "$(dirname "$0")/.."
if [ "$#" -eq 0 ]; then
    cargo build --workspace --release --offline
fi
injector="${1:-./target/release}/equicord-inject"

test_dir=$(mktemp -d)
trap 'rm -rf "$test_dir"' EXIT
trap 'exit 1' HUP INT TERM

printf '%s\n' 'Checking that unrelated executables do not initialize the loader.'
EQUICORD_HOME="$test_dir/unrelated" "$injector" /bin/sleep 1
test ! -e "$test_dir/unrelated/equicord.log"

printf '%s\n' 'Checking that Phoenix helpers do not initialize the loader.'
cp /bin/sh "$test_dir/discord-phoenix-cef-helper"
EQUICORD_HOME="$test_dir/helper" "$injector" \
    "$test_dir/discord-phoenix-cef-helper" -c 'sleep 1'
test ! -e "$test_dir/helper/equicord.log"

printf '%s\n' 'Checking the main executable, inherited preload, and hook self-test.'
cp /bin/sh "$test_dir/discord-phoenix"
mkdir -p "$test_dir/main/settings"
printf '%s\n' 'useQuickCss=0' > "$test_dir/main/settings/native.cfg"
EQUICORD_HOME="$test_dir/main" "$injector" \
    "$test_dir/discord-phoenix" -c 'sleep 1; :'
log_file="$test_dir/main/equicord.log"
test "$(grep -c 'loaded into ' "$log_file")" -eq 1
grep -Fq "loaded into $test_dir/discord-phoenix " "$log_file"
grep -Eq 'Equicord [^ ]+ on linux x86_64' "$log_file"
grep -Fq 'access gate: blocked function not unique (0 matches)' "$log_file"
grep -Fq 'hook: self-test ok' "$log_file"
grep -Fq 'build expiry: locator not found (no candidates)' "$log_file"
grep -Fq 'settings: settings section renderer not found (no candidates)' "$log_file"
grep -Eq '\(pid [0-9]+, unix_ms [0-9]+\)' "$log_file"

printf '%s\n' 'Checking the DiscordDevelopment executable.'
cp /bin/sh "$test_dir/DiscordDevelopment"
EQUICORD_HOME="$test_dir/development" "$injector" \
    "$test_dir/DiscordDevelopment" -c 'sleep 1; :'
grep -Fq "loaded into $test_dir/DiscordDevelopment " "$test_dir/development/equicord.log"

settings_file="$test_dir/main/settings/settings.json"
grep -Fq '"useQuickCss": false' "$settings_file"
printf '%s\n' 'useQuickCss=1' > "$test_dir/main/settings/native.cfg"
printf '%s\n' 'Checking that a new process keeps the migrated settings.'
EQUICORD_HOME="$test_dir/main" "$injector" \
    "$test_dir/discord-phoenix" -c 'sleep 1; :'
grep -Fq '"useQuickCss": false' "$settings_file"
test "$(grep -c 'loaded into ' "$log_file")" -eq 2

printf '%s\n' 'Linux loader checks passed.'
