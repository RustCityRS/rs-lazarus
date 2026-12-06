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
