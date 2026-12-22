// Builds manifest.json for a GitHub release from its uploaded assets.
// Usage: node scripts/generate-release-manifest.mjs <tag> [outFile=manifest.json]
import { execFileSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const RELEASE_URL = 'https://github.com/codemie-ai/codemie-connect/releases/download';

// First matching pattern in list order wins (deterministic tie-break).
const PLATFORMS = {
  'darwin-aarch64': [/^CodeMie-Connect-.+-aarch64\.dmg$/],
  'windows-x86_64': [/^CodeMie-Connect-.+-x64-setup\.exe$/, /^CodeMie-Connect-.+-windows-amd64\.exe$/],
};

// Connect's "What's new" shows the release notes; past this many characters they are cut.
const NOTES_LIMIT = 8000;

export function buildManifest({ tag, assetNames, body }) {
  const platforms = {};
  for (const [key, patterns] of Object.entries(PLATFORMS)) {
    for (const pattern of patterns) {
      const name = assetNames.find((n) => pattern.test(n));
      if (name) {
        platforms[key] = { url: `${RELEASE_URL}/${tag}/${name}` };
        break;
      }
    }
  }
  const manifest = { version: tag.replace(/^v/, ''), platforms };
  // The release body, trimmed and cut between characters (never inside an emoji); none when blank.
  const notes = [...String(body ?? '').trim()].slice(0, NOTES_LIMIT).join('');
  if (notes) manifest.notes = notes;
  return manifest;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [tag, outFile = 'manifest.json'] = process.argv.slice(2);
  if (!tag) {
    console.error('usage: generate-release-manifest.mjs <tag> [outFile]');
    process.exit(2);
  }
  const { assets, body } = JSON.parse(execFileSync('gh', ['release', 'view', tag, '--json', 'assets,body'], { encoding: 'utf8' }));
  const manifest = buildManifest({ tag, assetNames: assets.map((a) => a.name), body });
  if (Object.keys(manifest.platforms).length === 0) {
    console.error(`no installer assets matched any platform for ${tag}; refusing to write ${outFile}`);
    process.exit(1);
  }
  if (!manifest.platforms['windows-x86_64']) {
    // Windows' installer is added by hand (README, "Windows installer"): without it Connect on
    // Windows isn't offered this version.
    console.error(`::warning::${tag} has no Windows installer; upload it and generate the manifest again`);
  }
  writeFileSync(outFile, JSON.stringify(manifest, null, 2) + '\n');
}
