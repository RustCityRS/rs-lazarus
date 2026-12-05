import { pathToFileURL } from 'node:url';

const [entry, method, first] = process.argv.slice(2);
const classes = await import(pathToFileURL(entry).href);
if (method === 'observeMovedInitializer' && !Object.hasOwn(classes.SeedLookup ?? {}, 'table')) {
    throw new Error('Expected the mapped field SeedLookup.table');
}
const owners = Object.values(classes).filter(owner => typeof owner === 'function' && Object.hasOwn(owner, method));
if (owners.length !== 1) throw new Error(`Expected one owner for ${method}, found ${owners.length}`);
const probe = owners[0] as Record<string, (leftFirst: boolean) => Int32Array>;
console.log(probe[method](first === 'true').join('\n'));
