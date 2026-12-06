// Packs a built extension into a signed CRX₃ file.
//
// Chrome does not verify signatures on a directory loaded through "Load
// unpacked", so the zip stays the install path for normal users. A CRX is what
// managed deployments and Chromium builds can install; it carries an RSA
// signature over the exact zip that ships next to it.
//
// The format is documented in
// `components/crx_file/crx3.proto` in Chromium:
//
//   [4] "Cr24"  [4] version=3 (LE)  [4] header length (LE)  [N] header  [M] zip
//
// The signature covers `"CRX3 SignedData\0" + len(signed_header) (LE u32) +
// signed_header + zip`, so the header itself is built after the signature.
//
// Usage:
//   node scripts/crx.mjs public-key --key mem2-crx.pem
//   node scripts/crx.mjs pack --key mem2-crx.pem --zip in.zip --out out.crx

import { createHash, createPrivateKey, createPublicKey, sign } from "node:crypto";
import { readFile, writeFile } from "node:fs/promises";
import { pathToFileURL } from "node:url";

const CONTEXT = Buffer.from("CRX3 SignedData\0", "utf8");
const MAGIC = Buffer.from("Cr24", "ascii");
const VERSION = 3;

/// Reads an RSA private key in PKCS#1 or PKCS#8 PEM form.
function loadKey(pem) {
  const key = createPrivateKey(pem);
  if (key.asymmetricKeyType !== "rsa") {
    throw new Error(`the CRX key must be RSA (got ${key.asymmetricKeyType})`);
  }
  return key;
}

/// The X.509 SubjectPublicKeyInfo DER block Chrome stores in the header and in
/// the manifest's `key` field.
function spkiOf(privateKey) {
  return createPublicKey(privateKey).export({ type: "spki", format: "der" });
}

/// The 16-byte CRX id: the first 128 bits of SHA-256 over the SPKI block.
function crxId(spki) {
  return createHash("sha256").update(spki).digest().subarray(0, 16);
}

/// Chrome's extension id: each nibble of `crx_id` mapped onto `a`–`p`.
function extensionIdOf(spki) {
  const alphabet = "abcdefghijklmnop";
  return [...crxId(spki)]
    .map((byte) => alphabet[byte >> 4] + alphabet[byte & 0x0f])
    .join("");
}

/// Base64 SPKI, the value a manifest's `key` field holds.
export function publicKeyBase64(privateKeyPem) {
  return spkiOf(loadKey(privateKeyPem)).toString("base64");
}

// --- Minimal protobuf encoding (only the two messages CRX₃ needs) ----------

function varint(value) {
  const bytes = [];
  let rest = value;
  while (rest >= 0x80) {
    bytes.push((rest % 0x80) | 0x80);
    rest = Math.floor(rest / 0x80);
  }
  bytes.push(rest);
  return Buffer.from(bytes);
}

function field(number, wireType, payload) {
  return Buffer.concat([
    varint((number << 3) | wireType),
    varint(payload.length),
    payload,
  ]);
}

function lengthPrefixed32(value) {
  const buffer = Buffer.alloc(4);
  buffer.writeUInt32LE(value, 0);
  return buffer;
}

/// Builds the signed CRX₃ bytes for `zip`.
export function packCrx(zip, privateKeyPem) {
  const privateKey = loadKey(privateKeyPem);
  const spki = spkiOf(privateKey);

  // SignedData { crx_id = 1 }
  const signedHeader = field(1, 2, crxId(spki));
  const signedBytes = Buffer.concat([
    CONTEXT,
    lengthPrefixed32(signedHeader.length),
    signedHeader,
    zip,
  ]);
  // RSA-PKCS#1 v1.5 with SHA-256, which is what `sha256_with_rsa` names.
  const signature = sign("sha256", signedBytes, privateKey);

  // AsymmetricKeyProof { public_key = 1, signature = 2 }
  const proof = Buffer.concat([
    field(1, 2, spki),
    field(2, 2, signature),
  ]);
  // CrxFileHeader { sha256_with_rsa = 2, signed_header_data = 10000 }
  const header = Buffer.concat([
    field(2, 2, proof),
    field(10000, 2, signedHeader),
  ]);

  return Buffer.concat([
    MAGIC,
    lengthPrefixed32(VERSION),
    lengthPrefixed32(header.length),
    header,
    zip,
  ]);
}

export function extensionId(privateKeyPem) {
  return extensionIdOf(spkiOf(loadKey(privateKeyPem)));
}

// --- CLI -------------------------------------------------------------------

function parseFlags(argv) {
  const flags = {};
  for (let index = 0; index < argv.length; index += 2) {
    const name = argv[index];
    const value = argv[index + 1];
    if (!name?.startsWith("--") || value === undefined) {
      throw new Error(`expected --key/--zip/--out, got ${argv.join(" ")}`);
    }
    flags[name.slice(2)] = value;
  }
  return flags;
}

async function main(argv) {
  const [command, ...rest] = argv;
  const flags = parseFlags(rest);

  if (command === "public-key") {
    if (!flags.key) throw new Error("public-key needs --key <private.pem>");
    const pem = await readFile(flags.key, "utf8");
    process.stdout.write(`${publicKeyBase64(pem)}\n`);
    process.stderr.write(`extension id: ${extensionId(pem)}\n`);
    return;
  }

  if (command === "pack") {
    if (!flags.key || !flags.zip || !flags.out) {
      throw new Error("pack needs --key <private.pem> --zip <in.zip> --out <out.crx>");
    }
    const pem = await readFile(flags.key, "utf8");
    const zip = await readFile(flags.zip);
    const crx = packCrx(zip, pem);
    await writeFile(flags.out, crx, { mode: 0o644 });
    process.stdout.write(
      `wrote ${flags.out} (${crx.length} bytes, extension id ${extensionId(pem)})\n`,
    );
    return;
  }

  throw new Error("usage: crx.mjs public-key|pack ...");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main(process.argv.slice(2)).catch((error) => {
    process.stderr.write(`crx: ${error.message}\n`);
    process.exitCode = 1;
  });
}
