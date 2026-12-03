//! Revision 742's GLSL Model table calls both underwater programs "UnderwaterGround".
//! The client asks for "UnderwaterGroundSpecular" for ShaderMode 5. Repair that record
//! when its decoder finishes reading the shader filenames and preprocessor definitions.

use lazarus_classfile::{ClassFile, Instruction, MethodInfo};
use lazarus_mapping::NameResolver;

/// Identifies the 742 effect decoder by its JVM fields and their wire order, before TS naming.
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
    Some(format!(
        "        // Lazarus patch for the mislabeled ShaderMode 5 entry in the 742 GLSL Model table.
        if (this.{name} === 'UnderwaterGround' && this.{vertex} === 'Model.vertex.glsl' &&
            this.{fragment} === 'Model.fragment.glsl' && this.{defines}?.some(d => d?.{key} === 'ShaderMode' && d.{value} === '5')) {{
            this.{name} = 'UnderwaterGroundSpecular';
        }}
"
    ))
}
