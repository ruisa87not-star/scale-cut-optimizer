import base from './vite.config.js';

export default {
  ...base,
  build: { ...base.build, outDir: '../rust-preview/target/ui' },
  plugins: [...base.plugins, {
    name: 'rust-preview',
    enforce: 'pre',
    transform(code, id) {
      if (!/\/src\/(main\.jsx|localization\.js|reportWorkbook\.js)$/.test(id)) return;
      code = code.replaceAll('C++', 'Rust');
      if (id.endsWith('/main.jsx')) {
        code = code.replace("import packageInfo from '../package.json';",
          "import './previewBridge.js'; const packageInfo = {version: '2.0 Rust Preview 4'};");
      }
      return code;
    }
  }]
};
