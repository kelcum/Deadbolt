# Equicord Mappings

Fetches the newest Discord Phoenix image of each platform and runs the loader's
locator tests with all three set, in one command.

The images are read on any host, but the tests are not all built on every host.
Some loader modules and their tests only build on Windows, fewer build on Linux
and fewer again on macOS. A full run over all three images needs a Windows host.
On Linux or macOS the tool still sets all three variables, and after the run it
names the modules that host left out.

A loader test whose variable is unset returns early, and the test harness counts
that as passed. The tool cannot see which tests read which image, so exit 0 only
means nothing failed. After the run it names every variable it did not set (a
platform not fetched or not picked), whose tests count as passed without running.

It is a standalone crate (its own workspace), so its download and TLS deps stay
out of the loader builds. Nothing it downloads is ever run, the tests only read
the binaries.

## Setup

The update server's address is not in the repository. Put its address in
`tools/equicord-images/manifest-url.local` (git ignores that file), or set
`EQUICORD_IMAGES_MANIFEST_URL`. Use either a manifest template with
`{platform}`, `{arch}` and `{channel}`, or a direct Discord Tracker index URL.
For the tracker, the tool reads `phoenix.canary` (set `EQUICORD_IMAGES_CHANNEL` to `development`, `ptb`
or `stable` for another channel) and selects the requested
platform and architecture. Set `EQUICORD_IMAGES_VERSION` to fetch an older
build of that channel instead of the newest. Without either address, the tool stops and says
which file to create.

The loader build needs the bundled plugins, so run `pnpm install` and
`pnpm run bundle` in `plugins/` once first.

## Use

```
cd tools/equicord-images
cargo run --release
```

That fetches Windows x64, Linux x64 and macOS arm64, then runs
`cargo test -p equicord-loader -- --test-threads=1` in the repository root with
`EQUICORD_TEST_PE`, `EQUICORD_TEST_ELF` and `EQUICORD_TEST_MACHO` set to the
three binaries. Any `EQUICORD_TEST_*` already in your shell is cleared for that
run, so an image the tool could not fetch is reported as not fetched instead of
quietly testing whatever your shell pointed at. The last lines say which
version went into each variable and the pass, fail and ignore counts. A run
where no test passed or failed (a filter that matched nothing) counts as a
failure.

- `cargo run --release -- win-x64 osx-x64` picks the targets (one per platform).
- `cargo run --release -- -- gpui` passes a name filter to the test binary.
- `cargo run --release -- --repo ../../../other-checkout` runs the tests in
  another checkout with the same images.
- `cargo run --release -- --env` only fetches and prints the three variable
  assignments (PowerShell on Windows, sh elsewhere) to paste into your shell.
  Only those lines go to stdout, with an unset line for a target that was not
  fetched. Progress and the summary go to stderr.

## Daily run

`.github/workflows/images.yml` runs the tool every day and on demand. GitHub
only runs a scheduled or manual workflow that is on the default branch, so it
starts once the file is on `main`. It uses a Windows runner with `dev` checked
out and `EQUICORD_SURVEY_PINS=1`, so a build that has a pin file is checked
against it and a new build is surveyed. A survey fails only where a locator
breaks or a test needs a by-hand value. An optional locator that comes back
empty still passes, so read the survey lines of a new build.

The address comes from the repository secret `EQUICORD_IMAGES_MANIFEST_URL`.
Without it the run fails on Equicord/Equicord-2 and skips with a line that says
so anywhere else. Under GitHub Actions the tool registers the manifest and
package addresses as secrets before it requests them, and the loader tests it
starts do not get the address. A failed run is the alert.

## What it checks

Each package goes to `phoenix-images/<platform>-<arch>/` in the repository
root, which git ignores. The download is https only and capped at 2 GiB. A
manifest template supplies the package size and sha256, which the tool checks.
A Discord Tracker index does not supply those values, so the tool computes a
local sha256 for caching; this does not authenticate the package. The package
is a Brotli tar holding `delta_manifest.json` and a `files` folder. Unpacking
refuses links, devices, absolute paths, `..`, names Windows cannot hold and anything outside
those two entries, stops at 3 GiB, and every file must match its hash in the
manifest with nothing missing or extra. It unpacks into a temporary folder and
renames it to the version only when all of that passed, with a marker holding
the package sha256, then drops the package. A manifest template lets a later
run compare that marker with the publisher's hash. The tracker supplies no
publisher hash, so its cache uses the version and a valid local marker instead.
A missing marker means a fresh fetch; a matching marker without the binary is
reported as such.

Old versions are not cleaned up. Delete `phoenix-images/` to get the space
back (about 2.5 GB for the three platforms).
