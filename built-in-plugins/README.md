# Built-in Plugins (`built-in-plugins/`)

Official Python add-ons maintained in this repository and synced into each user's:

```
<config_dir>/plugins/
  built-in-plugins/   # Synced & updated from this folder (Settings → Models & Add-ons → Add-ons)
  external-plugins/   # User-installed add-ons (.py, .zip, or folder)
```

On Windows `<config_dir>` is `%APPDATA%\Duckx\DuckxCanvas`.

Official add-ons currently include `hello_plugin` (stdlib example) and `pbrfusion4` (image-to-PBR depth/normal maps; users download `PBRFusion4.safetensors` themselves).

## Adding a Built-in Plugin

Create either:
- A package folder: `built-in-plugins/<plugin_name>/__init__.py` (plus optional helper modules and `requirements.txt`), or
- A single-file plugin: `built-in-plugins/<plugin_name>.py`.

Each entry point defines `duckx_info` and `def main(addon: duckx.Addon):`:

```python
import duckx

duckx_info = {
    "id": "duckx.my_plugin",
    "name": "My Plugin",
    "version": (1, 0, 0),
    "author": "Duckx Canvas",
    "category": "AI",
    "description": "Short summary shown in Settings → Add-ons.",
}

def main(addon: duckx.Addon):
    ...
```

## How In-App Updates Work

1. **Check for updates:** queries the latest commit touching `built-in-plugins/` on `main` using GitHub's Commits API with ETag (`If-None-Match`) caching.
2. **Update Built-in:** freshly downloads all valid plugin files into a staging directory (via GitHub Tree API + `raw.githubusercontent.com` pinned to the commit SHA, falling back to the branch zip archive if rate-limited) and swaps only `built-in-plugins/`.
3. Non-plugin top-level files (like this `README.md`) and subdirectories without `__init__.py` are skipped automatically. User `external-plugins/` and enable/disable toggles are never overwritten.
