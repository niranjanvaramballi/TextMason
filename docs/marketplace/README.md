# TextMason extension marketplace

The marketplace has no server. The catalog is one JSON file, `index.json`, in a public GitHub repository.
TextMason downloads it over HTTPS, keeps a copy for an hour in `<userData>/marketplace-cache.json`, and shows
that copy when the network is down. Each entry links to a packaged `.zip` and lists the zip's exact size and its
SHA-256 hash.

Default index: `https://raw.githubusercontent.com/niranjanvaramballi/textmason-extensions/main/index.json`.
The setting `extensions.marketplaceUrl` points TextMason at a different index, such as a company-internal one.
It must be an `https://` link.

## What happens on Install

1. TextMason finds the entry in the index. Entries that need a different TextMason version (`engines.textmason`)
   are shown, but they cannot be installed.
2. It downloads `download` over HTTPS. Redirects are followed only to other `https://` links, and at most 5 of
   them. A download larger than `size` is cut off.
3. It checks that the size and the SHA-256 match the entry **before** unpacking anything. If either one is
   different, the download is refused.
4. The zip then takes the same path as **Install from .zip…**: it is unpacked into a private staging folder,
   checked against the zip rules (no `..`, no links, 100 MB limit, …) and validated as an extension. The
   package must have the same `id` and `version` as the entry. The usual confirmation lists the permissions
   from the package itself. Extensions that ask for `network` or `process.spawn` also need the native system
   dialog.

The index only says where to find a package and which bytes to expect. Whoever can change the index decides
what users can download, so review pull requests to the index repository carefully. The package's own
manifest and the user's confirmation decide what gets installed.

**Updates.** When an installed extension has a lower version than its index entry, and the new version runs on
this TextMason, the Extensions view shows *update x.y.z* and an **Update** button. This check uses the cached
index, so it never waits for the network.

## Index format

Schema: [`index.schema.json`](index.schema.json). Working example: [`index.example.json`](index.example.json),
built from the two samples in [`../examples/extensions`](../examples/extensions).

```json
{
  "schema": 1,
  "extensions": [
    {
      "id": "acme.toml-tools",
      "name": "TOML Tools",
      "publisher": "acme",
      "description": "Formatting and snippets for TOML.",
      "version": "1.2.0",
      "engines": { "textmason": ">=0.2.0 <1" },
      "permissions": ["workspace.read"],
      "download": "https://github.com/acme/toml-tools/releases/download/v1.2.0/acme.toml-tools-1.2.0.zip",
      "sha256": "…64 hex digits…",
      "size": 18342,
      "homepage": "https://github.com/acme/toml-tools",
      "icon": "https://raw.githubusercontent.com/acme/toml-tools/main/icon.png"
    }
  ]
}
```

| Field | Rule |
|---|---|
| `id` | `<publisher>.<name>`, exactly as in the package's `package.json`. Unique in the index. |
| `name`, `description` | Shown on the card (`displayName` and `description` from `package.json`). |
| `version` | Semantic version, the same as in the package. |
| `engines.textmason` | Range of TextMason versions, the same as in the package. |
| `permissions` | Copy of the package's `permissions`. Shown before download. |
| `download` | `https://` link to the `.zip`. |
| `sha256`, `size` | Hash and byte count of exactly that file. |
| `homepage` | `https://` link to the source code or the documentation. |
| `icon` | Optional `https://` link to an image. |

TextMason skips entries that break these rules and logs why in the **Extension Output** panel. The rest of the
catalog still loads. An index without `"schema": 1` is rejected as a whole, and TextMason keeps showing the
last good copy.

## Publishing an extension

1. **Package it.** `scripts/marketplace-entry.mjs` (in the TextMason repository; it needs only Node.js 22 or
   newer) packs a folder into a reproducible zip and prints the entry:

   ```sh
   node scripts/marketplace-entry.mjs --pack path/to/my-extension --out acme.my-ext-1.0.0.zip \
     --download https://github.com/acme/my-ext/releases/download/v1.0.0/acme.my-ext-1.0.0.zip \
     --homepage https://github.com/acme/my-ext
   ```

   To build an entry from a zip you already have:
   `node scripts/marketplace-entry.mjs acme.my-ext-1.0.0.zip --download <https url> --homepage <https url>`.
   Add `--icon <https url>` for an icon. Add `--index path/to/index.json` to add the entry to an index file, or to
   replace an older entry for the same id. Entries stay sorted by id.

2. **Upload the zip** to the address you gave as `--download`. A GitHub release asset of your extension's
   repository works well. Never replace a file that has already been published. Publish a new version under
   a new file name instead, because the hash in the index has to keep matching.

3. **Open a pull request** to the index repository that adds or updates your entry in `index.json`. Install the
   new entry once before merging: point `extensions.marketplaceUrl` at the raw `index.json` of your PR branch,
   then install from the **Marketplace** tab.

To release an update, package the new version, upload it, and open a pull request that changes the entry. Its
`version`, `download`, `sha256` and `size` all change together.

## Setting up the index repository (maintainer, once)

1. Create the public repository `textmason-extensions` under the GitHub account in the default URL, with
   `main` as the default branch.
2. Copy into it `index.example.json` (as `index.json`), `index.schema.json`, and the `dist/` folder with the two
   sample zips. The example entries link to `…/textmason-extensions/main/dist/<file>.zip`. If you host the
   samples somewhere else, run the script again with that `--download` address.
3. Add a short README that says what the repository is and links to the *Publishing an extension* steps above.
   Then protect `main` so that changes need a reviewed pull request.
4. Optional: add a GitHub Action that validates `index.json` against `index.schema.json` on every pull request
   (for example with `ajv-cli`), and that downloads each changed entry to check its `size` and `sha256`.

If you use another account or repository name, change `DEFAULT_INDEX_URL` in `crates/tm-ext/src/market.rs`. If
you only want to try it out, set `extensions.marketplaceUrl` instead.
