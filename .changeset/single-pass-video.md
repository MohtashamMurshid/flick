---
default: patch
---

# Half the GPU time for ordinary video

Standard-range video without effects is drawn in one pass, straight to the screen, which halves the GPU time and saves some CPU. HDR, wide-gamut color, effects, and high-quality scaling keep the full pipeline.
