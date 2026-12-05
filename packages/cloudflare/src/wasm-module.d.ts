// A `.wasm` file imported in a Cloudflare Worker is the compiled module.
declare module "*.wasm" {
  const module: WebAssembly.Module;
  export default module;
}
