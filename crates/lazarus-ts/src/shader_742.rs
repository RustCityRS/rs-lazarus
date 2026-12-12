//! Compatibility fixes for revision 742's programmable OpenGL toolkit.

use lazarus_classfile::{ClassFile, Instruction, MethodInfo};
use lazarus_mapping::NameResolver;

/// Revision 742's GLSL Model table calls both underwater programs "UnderwaterGround".
/// Identify the effect decoder by its JVM fields and wire order and repair the ShaderMode 5 record.
pub(crate) fn decoder_epilogue(
    revision: Option<&str>,
    class: &ClassFile,
    method: &MethodInfo,
    names: &NameResolver,
) -> Option<String> {
    if revision.is_some_and(|rev| rev != "742")
        || class.this_class != "et"
        || !matches!(method.descriptor.as_str(), "(Lez;B)V" | "(Lez;)V")
        || method.access_flags.is_static()
    {
        return None;
    }
    let writes = method.code.as_ref()?.instructions.iter().filter_map(|i| {
        let Instruction::PutField(index) = i.op else {
            return None;
        };
        class.constant_pool.field_ref(index).ok()
    });
    let fields = ["n", "k", "d", "b", "r"];
    if !writes
        .map(|f| (f.owner, f.name))
        .eq(fields.map(|f| ("et".to_owned(), f.to_owned())))
    {
        return None;
    }
    let string = "Ljava/lang/String;";
    let field = |owner, name, desc| {
        names
            .resolve_field(owner, name, desc)
            .map(|f| f.ts_name.as_str())
    };
    let name = field("et", "n", string)?;
    let vertex = field("et", "k", string)?;
    let fragment = field("et", "d", string)?;
    let defines = field("et", "r", "[Leq;")?;
    let key = field("eq", "n", string)?;
    let value = field("eq", "k", string)?;
    // A plain loop, not `some(d => ...)`: the WasmGC build compiles this TypeScript and has no closures.
    Some(format!(
        "        // Lazarus patch for the mislabeled ShaderMode 5 entry in the 742 GLSL Model table.
        const patchDefines = this.{defines};
        if (this.{name} === 'UnderwaterGround' && this.{vertex} === 'Model.vertex.glsl' &&
            this.{fragment} === 'Model.fragment.glsl' && patchDefines !== null) {{
            for (let patchIndex = 0; patchIndex < patchDefines.length; patchIndex++) {{
                const define = patchDefines[patchIndex];
                if (define !== null && define.{key} === 'ShaderMode' && define.{value} === '5') {{
                    this.{name} = 'UnderwaterGroundSpecular';
                    break;
                }}
            }}
        }}
"
    ))
}

/// 742 hs.d and hs.b queue an ARGB word that hs.k writes to four vertices with Unsafe.putInt.
/// D3D accepts that layout. GLX (ys.fe == 1) uses glColorPointer with four unsigned RGBA bytes.
pub(crate) fn sprite_colour_prologue(
    revision: Option<&str>,
    class: &ClassFile,
    method: &MethodInfo,
    names: &NameResolver,
    args: &[String],
) -> Option<String> {
    if revision.is_some_and(|rev| rev != "742")
        || class.this_class != "hs"
        || method.access_flags.is_static()
    {
        return None;
    }
    let slot = match method.descriptor.as_str() {
        "(FFFFFFFFLhr;I)V" => 10,
        "(FFFFFFFFFFFFFFFFLhr;I)V" => 18,
        _ => return None,
    };
    let code = &method.code.as_ref()?.instructions;
    let field_is = |index, name, desc| {
        class
            .constant_pool
            .field_ref(index)
            .is_ok_and(|f| f.owner == "hs" && f.name == name && f.descriptor == desc)
    };
    // Match the unconverted write this.a[this.r] = colour, including the obfuscator's method copies.
    use Instruction::{ALoad, GetField, IAStore, ILoad, IStore};
    if code.iter().any(|i| i.op == IStore(slot))
        || !code.windows(6).any(|w| {
            matches!((&w[0].op, &w[1].op, &w[2].op, &w[3].op, &w[4].op, &w[5].op),
            (ALoad(0), GetField(colours), ALoad(0), GetField(count), ILoad(i), IAStore)
            if *i == slot && field_is(*colours, "a", "[I") && field_is(*count, "r", "I"))
        })
    {
        return None;
    }
    let toolkit = &names.resolve_field("hs", "n", "Lys;")?.ts_name;
    let api = &names.resolve_field("ys", "fe", "I")?.ts_name;
    let colour = args.last()?;
    Some(format!(
        "        // 742 hs.k uploads this tint as a native word. GLX reads the vertex bytes in RGBA order.
        if (this.{toolkit}!.{api} === 1) {{
            {colour} = ({colour} & 0xff00ff00) | (({colour} & 0xff) << 16) | (({colour} >>> 16) & 0xff);
        }}
"
    ))
}
