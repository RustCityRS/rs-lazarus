## jagtheora

`jagtheora.wasm` uses the Xiph.Org Foundation's libogg, libtheora and libvorbis.
The CRC calculation in libogg's `framing.c` derives from public domain code by Ross Williams.

### Additional notices in libvorbis

The linear prediction routines in `lpc.c` carry both of the following notices.

```text
THE OggVorbis SOURCE CODE IS (C) COPYRIGHT 1994-2009
by the Xiph.Org Foundation https://xiph.org/

Copyright 1992, 1993, 1994 by Jutta Degener and Carsten Bormann,
Technische Universita"t Berlin

Any use of this software is permitted provided that this notice is not
removed and that neither the authors nor the Technische Universita"t
Berlin are deemed to have made any representations as to the
suitability of this software for any purpose nor are held responsible
for any defects of this software. THERE IS ABSOLUTELY NO WARRANTY FOR
THIS SOFTWARE.

As a matter of courtesy, the authors request to be informed about uses
this software has found, about bugs in this software, and about any
improvements that may be of general interest.

Berlin, 28.11.1994
Jutta Degener
Carsten Bormann
```
