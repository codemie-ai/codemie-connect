// Where a plugin's frame files are served (DESIGN 7.3): one host per plugin. Connect's native half
// knows the form of the address on this system, and whether plugin pages open at all (ruling R30):
// `plugins_request` `frames`, src-tauri/src/plugins/protocol.rs.
const PLUGIN_ID = /^[a-z][a-z0-9-]{1,40}$/;

/** `(id, path)` → the address, from native's answer `{address, why}`: `{id}` in `address` stands
 *  for the plugin. Where no plugin page opens, asking for one throws `why`. */
export function pluginUrls({ address, why } = {}) {
  return (id, path) => {
    if (why || !address) throw new Error(why || 'Plugin pages don’t open here.');
    if (!PLUGIN_ID.test(id)) throw new Error(`Not a plugin id: ${id}`);
    return `${address.replace('{id}', id)}${String(path).replace(/^\/+/, '')}`;
  };
}
