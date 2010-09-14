// Copied by rs-lazarus from its std/src/natives/jagdx/D3DLIGHT.ts into the RuneScape 2 (rev 618)
// client (built 2010-09-14), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// jagdx.D3DLIGHT: a D3DLIGHT9 the client fills before IDirect3DDevice.SetLight.

import type { ScriptClass } from '../../jvm/jni';
import * as peers from '../peers';
import { LightStruct } from './resources';

function light(self: object): LightStruct {
    const value = peers.nativeOf<LightStruct>(self);
    if (value === null) throw new Error('IllegalStateException: D3DLIGHT released');
    return value;
}

export const D3DLIGHT: ScriptClass = {
    natives: {
        // 742 jagdx.D3DLIGHT.Create/Destroy own the D3DLIGHT9 structure directly.
        // 742 jagdx.D3DLIGHT.Create()J
        'Create()J': () => peers.createPeer(new LightStruct()),
        // 742 jagdx.D3DLIGHT.Destroy(J)V
        'Destroy(J)V': (_cls, handle) => peers.free(handle),
        'Init()V': (self: object) => {
            peers.attachPeer(self, new LightStruct());
        },
        'SetType(I)V': (self: object, type: number) => {
            light(self).type = type;
        },
        'SetDiffuse(FFFF)V': (self: object, r: number, g: number, b: number, a: number) => light(self).diffuse.set([r, g, b, a]),
        'SetSpecular(FFFF)V': (self: object, r: number, g: number, b: number, a: number) => light(self).specular.set([r, g, b, a]),
        'SetAmbient(FFFF)V': (self: object, r: number, g: number, b: number, a: number) => light(self).ambient.set([r, g, b, a]),
        'SetPosition(FFF)V': (self: object, x: number, y: number, z: number) => light(self).position.set([x, y, z]),
        'SetDirection(FFF)V': (self: object, x: number, y: number, z: number) => light(self).direction.set([x, y, z]),
        'SetRange(F)V': (self: object, range: number) => {
            light(self).range = range;
        },
        'SetAttenuation(FFF)V': (self: object, constant: number, linear: number, quadratic: number) => light(self).attenuation.set([constant, linear, quadratic]),
        'SetSpotParams(FFF)V': (self: object, falloff: number, theta: number, phi: number) => {
            const l = light(self);
            l.falloff = falloff;
            l.theta = theta;
            l.phi = phi;
        },
    },
};
