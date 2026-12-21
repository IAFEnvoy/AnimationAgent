These fixtures are synthetic (no third-party footage). Each is 32x16 pixels
before display rotation. They can be regenerated using a complete FFmpeg:

- opaque.mp4: `testsrc2=s=32x16:r=10:d=2.1`, libx264 with `-g 10 -pix_fmt yuv420p`.
- vfr.mp4: `testsrc2=s=32x16:r=30:d=3.2` with the filter
  `select='if(lt(n,24),not(mod(n,5)),not(mod(n,7)))',setpts=PTS+0.4/TB`,
  `-fps_mode vfr -c:v libx264 -g 3 -pix_fmt yuv420p`.
- tail.mp4: `testsrc2=s=32x16:r=10:d=1.1` and `anullsrc=r=48000`;
  `-t 4 -c:v libx264 -g 5 -pix_fmt yuv420p -c:a aac`.
- alpha fixtures: feed 18 RGBA frames at 10 fps. In frame i (zero-based),
  each pixel's RGB is (15 + i * 10, 100, 220); each row has alpha 0 for
  10 pixels, 127 for 10 pixels, then 255 for 12 pixels. Use:
  - alpha.mov: `-c:v prores_ks -pix_fmt yuva444p10le -profile:v 4444`;
  - alpha.webm: `-c:v libvpx-vp9 -pix_fmt yuva420p -lossless 1 -auto-alt-ref 0`;
  - alpha-vp8.webm: `-c:v libvpx -pix_fmt yuva420p -auto-alt-ref 0`;
  - alpha.mkv: remux alpha.webm with `-map 0:v:0 -c copy -f matroska`.
- rotated.mp4: opaque.mp4 with the version-0 tkhd matrix (9 big-endian i32
  values) replaced with `[0, 65536, 0, -65536, 0, 0, 1048576, 0, 1073741824]`.
