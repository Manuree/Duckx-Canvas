# PBRFusion4 Built-in Add-on

Generate depth and normal maps from a texture or photo using **PBRFusion4**
(Apache-2.0). This add-on ships with Duckx Canvas. Model weights are **not**
bundled and are **never** downloaded automatically.

## Setup

1. Open **Settings → Add-ons**. If this add-on is missing, click **Update Built-in**.
2. Click **Install Deps** next to PBRFusion4 (installs PyTorch, Diffusers, and related packages into the managed venv).
3. Download `PBRFusion4.safetensors` (~4.3 GB) yourself:
   - https://huggingface.co/NightRaven109/PBRFusion4
4. Place the file in `models/custom/` or a Shared extra models folder (for example `PBRFusion4/PBRFusion4.safetensors`). The node lists **Custom** weights, the same category DepthPro2 uses.
5. In the Node graph, add **PBRFusion4** under `AI/PBR`, or wire **Load PBRFusion4** → **PBRFusion4**.
6. Click the `(i)` icon on the node header for the download link, folder, and example filename.

The model card recommends a GPU with at least 8 GB of VRAM.

`PBRFusion4_Albedo.safetensors` is a separate checkpoint and is not used by this add-on.

## License

PBRFusion4 weights, the ComfyUI reference nodes, and Lotus are Apache-2.0.
See `NOTICE` in this folder and the repository `THIRD_PARTY_NOTICES.md`.
