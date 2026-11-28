# Watch for changed jars

Code that infects jars rewrites plugins that are already on your server, and a plugin you installed months ago can change without an update. `jarsnitch baseline` records each jar's hashes. `jarsnitch verify` later tells you which jars changed on disk, which are new and which are gone, and what each changed jar adds.

Both are command line only. They read the files you name and never use the network.

## Record a baseline

```out $ jarsnitch baseline plugins/
Recorded 3 jars in jarsnitch-baseline.json:
  SampleShop.jar  SampleShop 1.4.0
  coreprotect.jar  CoreProtect 24.1
  griefprevention.jar  GriefPrevention 16.18.8

Later, jarsnitch verify plugins/ says whether any of these jars changed on disk.
The baseline records the jars as they are now, so record files you trust: jarsnitch check compares them with their official releases. Keep a copy where the server can't write.
```

› real output: jarsnitch 0.4.0, exit code 0

- The baseline goes in `jarsnitch-baseline.json` in the current folder. `--file <path>` puts it somewhere else. Running `baseline` again replaces it.
- It records the jars as they are now, so a jar that was already changed stays changed. [Check them against their official releases](check.md) and [scan them](scan.md) first.
- A plugin that can rewrite jars can rewrite the baseline too. Keep it, or a copy, where the server can't write: outside the server's folder or container, or in git.
- A jar that isn't a readable zip is recorded by its hash. A jar with a High finding gets a note.

## Verify

When every jar is the one you recorded:

```out $ jarsnitch verify plugins/
All 3 jars match the baseline in jarsnitch-baseline.json, made 2026-11-28 01:20 UTC.
Matching the baseline means a jar has the same bytes as when it was recorded; it isn't a check of what the code does. jarsnitch scan shows that.
```

› real output: jarsnitch 0.4.0, exit code 0

After `SampleShop.jar` was overwritten with another version (SampleShop is made up):

```out $ jarsnitch verify plugins/
== SampleShop.jar ==
SampleShop 1.4.0 -> 1.4.1
CHANGED since the baseline: sha256 62903a86fa08 -> 699600d2ac6a
Changes:
  plugin.yml authors: ExampleDev -> ExampleNewOwner
  plugin.yml version: 1.4.0 -> 1.4.1
  plugin.yml website: https://sampleshop.example.com -> https://shop-plugins.example.net

This jar ADDS:

HIGH     Can download and run code from the internet   [corr.download-and-run]
         The jar can fetch code that isn't in this file and run it, so this report can't tell you what that code does.
         at example/sampleshop/AddonLoader.load

HIGH     Possible hidden command   [corr.hidden-command]
         Typing a specific word in chat could give someone operator or run console commands, without that command appearing in the plugin's command list.
         at example/sampleshop/ChatListener

…

Code: 1 class changed, 2 added, 0 removed, 3 unchanged

INFO     Changed class: example/sampleshop/SampleShop

New classes (2): example/sampleshop/AddonLoader, example/sampleshop/ChatListener
Other files: ~ plugin.yml

The server or Java reads plugin.yml: it sets commands, permissions or what loads.

Since the baseline in jarsnitch-baseline.json, made 2026-11-28 01:20 UTC: 2 unchanged · 1 changed · 0 replaced · 0 new · 0 missing
If you made these changes, record them with jarsnitch baseline plugins/.
The baseline keeps hashes, not copies, so it can't show what changed inside a class. jarsnitch diff with a copy you trust shows that, and jarsnitch check compares a jar with its official release.
Matching the baseline means a jar has the same bytes as when it was recorded; it isn't a check of what the code does. jarsnitch scan shows that.
```

› real output: jarsnitch 0.4.0, exit code 2, the rest of what the jar adds and what it removes left out

Name the same jars or folders, and the same `--file`, as when you recorded the baseline. Jars that match aren't listed, only counted.

### What you get for each jar

| Result | Meaning |
|---|---|
| **unchanged** | The same size and SHA-256 as when it was recorded. |
| **CHANGED** | The same file name, different bytes. Then what the jar adds, removes and changes since the baseline, as in a [comparison of two versions](compare.md). |
| **REPLACED** | A file name that isn't in the baseline, of a plugin whose jar in the baseline is gone, as when an update has its version in the file name. Compared in the same way. |
| **NEW** | Not in the baseline. With its finding counts; `jarsnitch scan` shows the findings. |
| **MISSING** | In the baseline, not here now. |

A changed jar whose plugin still gives the same version gets a note: `the jar still says it's version 2.0.0, but its code differs from the baseline`. An update changes the version. Code added on disk usually doesn't.

A jar that was only re-zipped or signed again is changed too, with `Code: the same in both`.

### What a changed jar can't show

The baseline keeps one hash per class, not the code. So a changed class is listed with the notable and High rules its new code adds, but without the methods, fields and calls that changed. To see those, compare the jar with a copy you trust: `jarsnitch diff trusted.jar plugins/SampleShop.jar`, or `jarsnitch check` to compare it with its official release.

### Exit codes

| Code | Meaning |
|---|---|
| 0 | Every jar matches the baseline. |
| 1 | The baseline is missing or can't be read, a jar couldn't be read, or there was nothing to verify. |
| 2 | A jar changed, was replaced, is new or is gone, even if something else failed. |

## Run it on a schedule

With cron, which mails what a job prints, this prints only when something changed or failed:

```bash
0 * * * * out=$(jarsnitch verify /srv/minecraft/plugins/ --file /root/jarsnitch-baseline.json 2>&1) || echo "$out"
```

After you update or add a plugin yourself, record the folder again. The last lines of `verify` give the command.

`--json` prints the result as one object; see [JSON format](json.md#a-verification).

## What the baseline keeps

For each jar: its file name, size and SHA-256, its plugin descriptors, bundled and downloaded libraries and nested jars, its findings by rule and value, one SHA-256 for each class and for each other file, and which classes have notable or High rules. No code.

It's about 7% of the size of the jars: 24 MB for the [100 jars](../benchmarks.md) (368 MB) of the benchmark, which took 31 seconds to record. Verifying them when nothing has changed took 2 seconds; only changed, replaced and new jars are scanned.

A baseline made by another version of jarsnitch still works. That version can find more or less in the same code, so the summary says so when some of the changes listed may come from that. Record a new baseline after you upgrade.

## What it can't do

- It watches the jars you name. Code a plugin downloads or loads from somewhere else while running isn't in them; [`code.load`](rules.md#codeload--notable) and [`corr.download-and-run`](rules.md#corrdownload-and-run--high) point to that.
- It can't say who changed a jar, when or how.
- Matching the baseline says nothing about what the code does. A jar that had a High finding when you recorded it still has it.
