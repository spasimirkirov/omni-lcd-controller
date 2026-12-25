// Signs files for the update function, in the format of minisign.
//
//   node scripts/sign.mjs FILE...          writes FILE.minisig; the key is in UPDATE_SIGNING_KEY
//   node scripts/sign.mjs --new-key PATH   writes a new private key and prints the public one
import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { basename } from "node:path";

const publicBytes = (key) => Buffer.from(createPublicKey(key).export({ format: "jwk" }).x, "base64url");
const id = (key) => createHash("sha256").update(publicBytes(key)).digest().subarray(0, 8);

if (process.argv[2] === "--new-key") {
  const { privateKey } = generateKeyPairSync("ed25519");
  writeFileSync(process.argv[3], privateKey.export({ type: "pkcs8", format: "pem" }), { flag: "wx", mode: 0o600 });
  console.log(Buffer.concat([Buffer.from("Ed"), id(privateKey), publicBytes(privateKey)]).toString("base64"));
} else {
  if (!process.env.UPDATE_SIGNING_KEY) throw new Error("UPDATE_SIGNING_KEY is missing");
  const key = createPrivateKey(process.env.UPDATE_SIGNING_KEY);
  for (const file of process.argv.slice(2)) {
    const signature = sign(null, createHash("blake2b512").update(readFileSync(file)).digest(), key);
    // The program compares the name, so a signed older file cannot pass as a new one.
    const comment = basename(file);
    const both = sign(null, Buffer.concat([signature, Buffer.from(comment)]), key);
    writeFileSync(`${file}.minisig`, [
      "untrusted comment: Omni LCD Controller",
      Buffer.concat([Buffer.from("ED"), id(key), signature]).toString("base64"),
      `trusted comment: ${comment}`,
      both.toString("base64"), ""].join("\n"));
    console.log(`signed ${comment}`);
  }
}
