// Copied by rs-lazarus from its std/tools/bundleProperties.ts into the Old School RuneScape (rev
// 197) client (built 2021-05-28), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { relative, resolve } from 'node:path';
// TypeScript 7 has no stable JavaScript API yet: the type checker this needs is 6.0.3's.
import ts from 'typescript6';
import type { ManglePropertiesOptions } from 'terser';

function isClassMember(
    node: ts.Node,
): node is
    | ts.MethodDeclaration
    | ts.PropertyDeclaration
    | ts.AccessorDeclaration
    | ts.ParameterPropertyDeclaration {
    return (
        ((ts.isMethodDeclaration(node) ||
            ts.isPropertyDeclaration(node) ||
            ts.isAccessor(node)) &&
            ts.isClassLike(node.parent)) ||
        ts.isParameterPropertyDeclaration(node, node.parent)
    );
}

/**
 * Type-directed property mangling whitelist (matching `client-ts/bundleProperties.ts`).
 *
 * Uses the TypeScript TypeChecker over the target client's `tsconfig.json` so Terser only
 * mangles property spellings whose EVERY dotted access in the bundle resolves exclusively to
 * client/std class members (never DOM, WebGPU, ES stdlib, WASM exports, object literals,
 * interfaces, or string-literal reflection keys).
 */
export function clientPropertyMangling(
    clientDir: string,
    entrypoint: string,
    rawSources: string[],
): ManglePropertiesOptions {
    const absClientDir = resolve(clientDir);
    const tsconfigPath = resolve(absClientDir, 'tsconfig.json');
    const config = ts.readConfigFile(tsconfigPath, ts.sys.readFile);
    if (config.error) {
        throw new Error(ts.flattenDiagnosticMessageText(config.error.messageText, '\n'));
    }
    const { options, fileNames } = ts.parseJsonConfigFileContent(
        config.config,
        ts.sys,
        absClientDir,
    );

    const srcRoot = resolve(absClientDir, 'src');
    const resolvedSources = rawSources
        .map((s) => resolve(absClientDir, s))
        .filter((p) => ts.sys.fileExists(p));
    const rootNames = Array.from(
        new Set([
            resolve(absClientDir, entrypoint),
            ...resolvedSources,
            ...fileNames.filter((name) => name.endsWith('.d.ts')),
        ]),
    );

    const program = ts.createProgram(rootNames, options);
    const checker = program.getTypeChecker();

    const isClientSource = (filePath: string): boolean => {
        const abs = resolve(filePath);
        if (abs.endsWith('.d.ts') || !abs.endsWith('.ts')) return false;
        const rel = relative(srcRoot, abs);
        return !rel.startsWith('..') && !rel.startsWith('/') && !rel.startsWith('\\');
    };

    const members = new Set<string>();
    const reserved = new Set<string>();
    const accesses: ts.PropertyAccessExpression[] = [];

    function visit(node: ts.Node, clientFile: boolean): void {
        if (ts.isStringLiteralLike(node) || ts.isTemplateLiteralToken(node)) {
            // Includes reflection keys, serialized names, CSS/DOM IDs, and shader/worker strings.
            for (const word of node.text.match(/[$A-Z_a-z][$\w]*/g) ?? []) {
                reserved.add(word);
            }
        } else if (!clientFile && ts.isIdentifier(node)) {
            reserved.add(node.text);
        } else if (clientFile) {
            if (isClassMember(node) && ts.isIdentifier(node.name)) {
                members.add(node.name.text);
            } else if (ts.isPropertyAccessExpression(node)) {
                accesses.push(node);
            } else if (
                ts.isClassElement(node) ||
                ts.isTypeElement(node) ||
                ts.isObjectLiteralElementLike(node) ||
                ts.isBindingElement(node)
            ) {
                const name = ts.isBindingElement(node)
                    ? (node.propertyName ?? node.name)
                    : node.name;
                if (name && ts.isIdentifier(name)) {
                    reserved.add(name.text);
                }
            }
        }
        ts.forEachChild(node, (child) => visit(child, clientFile));
    }

    for (const file of program.getSourceFiles()) {
        visit(file, isClientSource(file.fileName));
    }

    // Terser renames a spelling across the whole bundle. Every dotted use must resolve to a
    // client class member so we never mangle external, DOM, WebGPU, or interface properties.
    for (const access of accesses) {
        const name = access.name.text;
        if (!members.has(name) || reserved.has(name)) continue;
        const declarations = checker.getSymbolAtLocation(access.name)?.getDeclarations();
        if (
            !declarations?.length ||
            !declarations.every((d) => isClassMember(d) && isClientSource(d.getSourceFile().fileName))
        ) {
            reserved.add(name);
        }
    }

    // If the entrypoint itself exports a `Client` class for external embedders, keep its public API.
    const entryFile = program.getSourceFile(resolve(absClientDir, entrypoint));
    const clientDecl = entryFile?.statements.find(
        (s) => ts.isClassDeclaration(s) && s.name?.text === 'Client',
    );
    if (clientDecl && ts.isClassDeclaration(clientDecl) && clientDecl.name) {
        const symbol = checker.getSymbolAtLocation(clientDecl.name);
        if (symbol) {
            for (const type of [
                checker.getDeclaredTypeOfSymbol(symbol),
                checker.getTypeOfSymbolAtLocation(symbol, clientDecl),
            ]) {
                for (const property of type.getProperties()) {
                    const declaration = property.valueDeclaration;
                    if (
                        !declaration ||
                        !(
                            ts.getCombinedModifierFlags(declaration) &
                            (ts.ModifierFlags.Private | ts.ModifierFlags.Protected)
                        )
                    ) {
                        reserved.add(property.name);
                    }
                }
            }
        }
    }

    const eligible = [...members]
        .filter((name) => !reserved.has(name))
        .map((name) => name.replaceAll('$', '\\$'));
    if (eligible.length === 0) {
        return { regex: /$^/, reserved: [...reserved], keep_quoted: true };
    }
    return {
        regex: new RegExp('^(?:' + eligible.join('|') + ')$'),
        reserved: [...reserved],
        keep_quoted: true,
    };
}
