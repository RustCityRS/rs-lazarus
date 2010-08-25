// Copied by rs-lazarus from its std/src/natives/jaclib/hardware_info/HardwareInfo.ts into the
// RuneScape 2 (rev 616) client (built 2010-08-25), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

// jaclib.hardware_info.HardwareInfo: DirectX diagnostics, OpenGL driver strings and CPUID, none of
// which a browser has. The client reports nulls as "unknown".

import type { ScriptClass } from '../../../jvm/jni';

export const HardwareInfo: ScriptClass = {
    natives: {
        'getCPUInfo()[I': () => null,
        'getDXDiagDisplayDevicesProps()[[Ljava/lang/String;': () => null,
        'getDXDiagSystemProps()[Ljava/lang/String;': () => null,
        'getOpenGLProps()[Ljava/lang/String;': () => null,
        // 614..623 legacy CPUID queries
        'getPackedBasicCPUInfo()I': () => 0,
        'getPackedProcessorInfo()I': () => 0,
        'isPentium4()Z': () => false,
    },
};
