// Renders every <pkg>/input.mjml, and every _host/<case>/input.mjml, with real mjml
// 5.4.0 and the config beside it (`.mjmlconfig.js` wins over `.mjmlconfig`) into
// expected.html. Each renders from its file with includes on, so a partial next to it
// loads. Run from this directory: `node generate.mjs`. Outputs are golden references;
// never edit them by hand.
import fs from 'node:fs'
import path from 'node:path'
import mjml2html from 'mjml'

const HOST_CASES = '_host'
const CONFIGS = ['.mjmlconfig.js', '.mjmlconfig']

function caseDirs() {
  const packages = fs.readdirSync('.').filter((name) => !name.startsWith('_'))
  const hostCases = fs.readdirSync(HOST_CASES).map((name) => path.join(HOST_CASES, name))
  return [...packages, ...hostCases].filter((dir) => fs.existsSync(path.join(dir, 'input.mjml')))
}

function configOf(dir) {
  const name = CONFIGS.find((config) => fs.existsSync(path.join(dir, config)))
  return path.resolve(dir, name)
}

for (const dir of caseDirs()) {
  const input = path.resolve(dir, 'input.mjml')
  const { html } = await mjml2html(fs.readFileSync(input, 'utf8'), {
    beautify: true,
    mjmlConfigPath: configOf(dir),
    filePath: input,
    ignoreIncludes: false,
  })
  fs.writeFileSync(path.join(dir, 'expected.html'), html)
  console.log(`wrote ${dir}/expected.html`)
}
