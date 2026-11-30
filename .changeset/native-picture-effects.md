---
default: minor
---

# Picture adjustments without leaving AVFoundation

Brightness, contrast, saturation, gamma, hue, and the sharpen, denoise, blur, grayscale, sepia, invert, posterize, edges, and vignette effects no longer hand an AVFoundation video to libmpv. The compositor applies them with Core Image on the GPU, at a third of libmpv's CPU for the same picture.
