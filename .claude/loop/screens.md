# Latest screens page

A Claude artifact that shows the newest named screenshots from
`target/browser/screenshots/`.

- artifact: https://claude.ai/artifact/WdGyz5jjgiDJyGT9LvJ155
- slug: efe9a57b-8bca-4972-b877-332dc06e42c4
- last version: 1796490751-3d88

To republish:

1. Run `just test`, so the screenshots are fresh.
2. Run `just screens-site`, which writes `target/screens/site/`.
3. Call the claude-artifacts `list_files` tool on the slug.
4. Call `publish_files` with the slug, `base_version` (the last version above),
   `mode: "replace"`, and every file in `target/screens/site/`. Pass the paths
   under `/Users/danny/Documents/GitHub/DreamOS/` (the real path; `~/git` is a
   symlink to it).
5. Write the new version here.

`just screens` and `just screens-publish` still build and publish the
single-file version to Artifact Share, for when that store is set up.
