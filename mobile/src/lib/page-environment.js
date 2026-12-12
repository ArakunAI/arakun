// Jest's environment for the shared code that still reads the page's globals
// (localStorage, document, location) until it has a native seam: the native
// one, with those taken from a jsdom page. A whole jsdom environment does not
// mix with React Native's test setup, and it would hide Node's fetch and
// WebCrypto, which these tests use as the page's tests did under Vitest.
// A test asks for it with `@jest-environment ./src/lib/page-environment.js`.
const { JSDOM } = require("jsdom");
const NativeEnvironment = require("jest-expo/src/preset/nativeEnvironment");

class PageEnvironment extends NativeEnvironment {
  constructor(config, context) {
    super(config, context);
    this.dom = new JSDOM("<!doctype html>", { url: "http://localhost:3000/" });
    const page = this.dom.window;
    const g = this.global;
    for (const name of ["document", "localStorage", "location", "history", "Event", "Storage"]) g[name] = page[name];
    // React Native's setup makes `window` the global object, which has no
    // events of its own in Node: the page's `window` events go to jsdom's.
    for (const name of ["addEventListener", "removeEventListener", "dispatchEvent"]) g[name] = page[name].bind(page);
  }

  async teardown() {
    this.dom.window.close();
    await super.teardown();
  }
}

module.exports = PageEnvironment;
module.exports.TestEnvironment = PageEnvironment;
