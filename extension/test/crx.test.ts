import {
  createHash,
  createPublicKey,
  generateKeyPairSync,
  verify,
} from "node:crypto";
import { describe, expect, it } from "vitest";

import { extensionId, packCrx, publicKeyBase64 } from "../scripts/crx.mjs";

// Independent protobuf reader: the test must not reuse the packer's encoder, or
// a field-number mistake would cancel out.
function readVarint(buffer: Buffer, offset: number): [number, number] {
  let value = 0;
  let shift = 0;
  for (;;) {
    const byte = buffer[offset++];
    value += (byte & 0x7f) * 2 ** shift;
    shift += 7;
    if ((byte & 0x80) === 0) return [value, offset];
  }
}

function fields(buffer: Buffer): Array<[number, Buffer]> {
  const out: Array<[number, Buffer]> = [];
  let offset = 0;
  while (offset < buffer.length) {
    let key: number;
    [key, offset] = readVarint(buffer, offset);
    const number = Math.floor(key / 8);
    const wire = key % 8;
    if (wire !== 2) throw new Error(`unexpected wire type ${wire}`);
    let length: number;
    [length, offset] = readVarint(buffer, offset);
    out.push([number, buffer.subarray(offset, offset + length)]);
    offset += length;
  }
  return out;
}

function u32(value: number): Buffer {
  const buffer = Buffer.alloc(4);
  buffer.writeUInt32LE(value, 0);
  return buffer;
}

const { publicKey, privateKey } = generateKeyPairSync("rsa", {
  modulusLength: 2048,
  publicKeyEncoding: { type: "spki", format: "pem" },
  privateKeyEncoding: { type: "pkcs8", format: "pem" },
});

const spki = createPublicKey(publicKey).export({ type: "spki", format: "der" });
const zip = Buffer.from("PK\u0003\u0004 this stands in for the archive");
const crx = packCrx(zip, privateKey);

describe("CRX3 packer", () => {
  it("writes the Cr24 container around the archive", () => {
    expect(crx.subarray(0, 4).toString("ascii")).toBe("Cr24");
    expect(crx.readUInt32LE(4)).toBe(3);
    const headerLength = crx.readUInt32LE(8);
    expect(headerLength).toBeGreaterThan(0);
    expect(crx.subarray(12 + headerLength)).toEqual(zip);
  });

  it("signs exactly the signed header and the archive", () => {
    const headerLength = crx.readUInt32LE(8);
    const header = fields(crx.subarray(12, 12 + headerLength));

    const proof = fields(header.find(([number]) => number === 2)![1]);
    const embeddedKey = proof.find(([number]) => number === 1)![1];
    const signature = proof.find(([number]) => number === 2)![1];
    const signedHeader = header.find(([number]) => number === 10000)![1];

    expect(embeddedKey).toEqual(spki);
    const crxId = fields(signedHeader).find(([number]) => number === 1)![1];
    expect(crxId).toEqual(createHash("sha256").update(spki).digest().subarray(0, 16));
    const signed = Buffer.concat([
      Buffer.from("CRX3 SignedData\0", "utf8"),
      u32(signedHeader.length),
      signedHeader,
      zip,
    ]);
    expect(verify("sha256", signed, publicKey, signature)).toBe(true);
  });

  it("derives the id and the public key from the private key", () => {
    expect(publicKeyBase64(privateKey)).toBe(spki.toString("base64"));

    const id = createHash("sha256").update(spki).digest().subarray(0, 16);
    const alphabet = "abcdefghijklmnop";
    const expected = [...id]
      .map((byte) => alphabet[byte >> 4] + alphabet[byte & 0x0f])
      .join("");
    expect(extensionId(privateKey)).toBe(expected);
    expect(extensionId(privateKey)).toMatch(/^[a-p]{32}$/);
  });
});
