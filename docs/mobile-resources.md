# Resources on phones

Horizon plays from resources prepared from your own copy of Minecraft: Java Edition
(`horizon-prepare`, [native-client.md](native-client.md#run-from-a-checkout)). Preparing runs Mojang's
own code in the vanilla exporters, which are Java, and a phone runs no Java
([#1750](https://github.com/horizon-rust/horizon/issues/1750)). So a phone takes resources prepared on a
computer: you pack them into one file there, copy the file to the phone, and the game imports it.

Horizon never publishes or downloads these files. A bundle is your own copy of the game's files moved
between your own devices: keep it to yourself.

## On your computer

Prepare as usual, then pack the result with the same Horizon release the phone runs:

```sh
horizon-prepare --prepare --complete
horizon-prepare bundle                       # writes horizon-resources-26.3.zip in the current folder
horizon-prepare bundle --to ~/phone.zip      # or anywhere else
horizon-prepare bundle --output DIR          # resources prepared into --output DIR
```

`bundle` refuses resources that are not prepared or were prepared by another release (what `--check`
reports, without the extras). Extras the preparation left out are only reported: without
`horizon-prepare sounds` the bundle is about 380 MB smaller and the game is silent.

## On the phone

Copy the file into the game's folder, keeping its name (`horizon-resources-*.zip`). At its next start
the game imports it into `resources/<version>` in that folder, checks it, and deletes the zip, as a
phone has little room for two copies. A later bundle replaces the earlier import only once it has been
imported whole, so a refused or cut-short copy leaves the game playing what it had. A refused bundle
stays where it is and the reason goes to the log.

Where the game's folder is depends on the app package (not built yet):

- Android: the app's own folder on shared storage, `Android/data/<package>/files/`, reachable over
  USB from a computer.
- iOS: the app's Documents folder, shown in the Files app when the app enables file sharing.

## The bundle

A zip whose first member, `horizon-bundle.json`, holds:

| Field | Meaning |
|---|---|
| `format` | The bundle's own layout, 1. A game refuses a newer one. |
| `minecraft` | The Minecraft version the resources were prepared for. |
| `schema`, `output_version` | The preparer's `SCHEMA` and `OUTPUT_VERSION`; both must be the game's own. |
| `files` | Every file as `[path, size]`, `/`-separated, relative to the resources folder. |

Then each listed file. Files compressed already (`.png`, `.ogg`, `.zip`...) are stored, the rest
deflated. An import refuses a member outside the folder, a member its index doesn't list, a size or
CRC that doesn't match, and a listed file the zip lacks. Code: `crates/horizon-prepare/src/bundle.rs`;
the game's side: `phone_resources` in `crates/horizon-client/src/game/runtime/launch_options.rs`.

## Not done yet

- The import runs before the window opens, with no progress on screen; a phone shows a blank screen
  while it runs.
- No file picker: the file must be copied into the game's folder. A picker (Android's Storage Access
  Framework, iOS's document picker) needs the app packages first.
- The launcher has no button for `bundle` yet.
