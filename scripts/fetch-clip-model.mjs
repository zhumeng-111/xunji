import fs from "node:fs";
import crypto from "node:crypto";
import path from "node:path";
import { fileURLToPath } from "node:url";

const expectedSize = 177674264;
const expectedSha256 =
  "c64c40f177a8756c7831cdaa932bfb30187ef2e85266e54ec838259d34d3fe2e";
const fileName = "chinese-clip-model-q4.onnx";
const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const target = path.join(
  repoRoot,
  "core",
  "assets",
  "models",
  "chinese-clip",
  fileName,
);
const urls = [
  process.env.XUNJI_CLIP_URL,
  `https://hf-mirror.com/Xenova/chinese-clip-vit-base-patch16/resolve/main/${fileName}`,
  `https://huggingface.co/Xenova/chinese-clip-vit-base-patch16/resolve/main/${fileName}`,
].filter(Boolean);

async function sha256File(file) {
  const hash = crypto.createHash("sha256");
  await new Promise((resolve, reject) => {
    fs.createReadStream(file)
      .on("data", (chunk) => hash.update(chunk))
      .on("end", resolve)
      .on("error", reject);
  });
  return hash.digest("hex");
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function downloadParallel(url, size, destination) {
  const connections = 16;
  const partSize = Math.ceil(size / connections);
  const handle = await fs.promises.open(destination, "w+");
  try {
    const tasks = [];
    for (let index = 0; index < connections; index += 1) {
      const start = index * partSize;
      const end = Math.min(size - 1, (index + 1) * partSize - 1);
      if (start > end) {
        continue;
      }
      tasks.push(
        (async () => {
          let lastError;
          for (let attempt = 1; attempt <= 8; attempt += 1) {
            try {
              const response = await fetch(url, {
                headers: { Range: `bytes=${start}-${end}` },
              });
              if (response.status !== 206) {
                throw new Error(`HTTP ${response.status}`);
              }
              const bytes = Buffer.from(await response.arrayBuffer());
              if (bytes.length !== end - start + 1) {
                throw new Error(`分片大小不符：${bytes.length}`);
              }
              await handle.write(bytes, 0, bytes.length, start);
              return;
            } catch (error) {
              lastError = error;
              await sleep(400 * attempt);
            }
          }
          throw lastError;
        })(),
      );
    }
    await Promise.all(tasks);
  } finally {
    await handle.close();
  }
}

async function downloadStream(url, destination) {
  const response = await fetch(url);
  if (!response.ok) {
    throw new Error(`HTTP ${response.status}`);
  }
  const bytes = Buffer.from(await response.arrayBuffer());
  await fs.promises.writeFile(destination, bytes);
}

async function main() {
  if (fs.existsSync(target)) {
    const existingSize = fs.statSync(target).size;
    if (
      existingSize === expectedSize &&
      (await sha256File(target)) === expectedSha256
    ) {
      console.log(`模型已存在且校验通过：${target}`);
      return;
    }
  }

  let lastError = null;
  for (const url of urls) {
    const temporary = `${target}.download`;
    try {
      console.log(`正在下载 Chinese-CLIP 模型：${url}`);
      const head = await fetch(url, { method: "HEAD", redirect: "follow" });
      if (!head.ok) {
        throw new Error(`HTTP ${head.status}`);
      }
      const size = Number(head.headers.get("content-length") || expectedSize);
      if (size !== expectedSize) {
        throw new Error(`文件大小不符：${size}`);
      }
      const acceptsRanges = /bytes/i.test(
        head.headers.get("accept-ranges") || "",
      );
      if (acceptsRanges) {
        await downloadParallel(url, size, temporary);
      } else {
        await downloadStream(url, temporary);
      }
      if ((await sha256File(temporary)) !== expectedSha256) {
        throw new Error("SHA-256 校验失败");
      }
      fs.mkdirSync(path.dirname(target), { recursive: true });
      fs.rmSync(target, { force: true });
      fs.renameSync(temporary, target);
      console.log(`下载完成：${target}`);
      return;
    } catch (error) {
      lastError = error;
      fs.rmSync(temporary, { force: true });
      console.error(`下载失败：${error.message}`);
    }
  }
  throw lastError || new Error("没有可用的模型下载地址");
}

main().catch((error) => {
  console.error(`无法下载 Chinese-CLIP 模型：${error.message}`);
  process.exit(1);
});
