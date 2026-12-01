---
default: patch
---

# Deinterlace at the frame rate by default on libmpv

When libmpv decodes interlaced video in software (DVDs, MPEG-2 and VC-1 broadcasts, interlaced H.264 on Apple silicon), automatic deinterlacing now gives one picture per frame, as VLC's default and Flick's AVFoundation engine do, instead of one per field. A 1080i MPEG-2 broadcast takes about 40% less CPU. Bwdif and Yadif 2× in the Video panel still give one picture per field.
