import assert from "node:assert/strict";
import test from "node:test";
import { StreamProviderError } from "ai";
import { describeError, isInvalidStreamArgument, withModelRetries } from "./runtime/recovery/modelRequests.ts";

test("retries a failed model step three times, honoring Retry-After, before handing the completed step to tools", async () => {
  let modelAttempts = 0;
  let toolRuns = 0;
  const delays: number[] = [];
  const result = await withModelRetries(async () => {
    if (++modelAttempts <= 3) throw { statusCode: 429, responseHeaders: { "retry-after": "1" } };
    return () => ++toolRuns;
  }, undefined, async (delay) => { delays.push(delay); });
  result();
  assert.equal(modelAttempts, 4);
  assert.equal(toolRuns, 1);
  assert.deepEqual(delays, [1000, 1000, 1000]);
  modelAttempts = 0;
  await assert.rejects(withModelRetries(async () => {
    modelAttempts++;
    throw Object.assign(new Error("socket closed"), { cause: { code: "UND_ERR_SOCKET" } });
  }, undefined, async () => {}), /socket closed/);
  assert.equal(modelAttempts, 4);
});

test("honors structured Gemini quota backoff even without a Retry-After header", async () => {
  let attempts = 0;
  const pauses: number[] = [];
  const error = { statusCode: 429, responseBody: JSON.stringify({
    error: { details: [{ "@type": "type.googleapis.com/google.rpc.RetryInfo", retryDelay: "21.125s" }] },
  }) };
  await withModelRetries(async () => {
    if (++attempts === 1) throw error;
  }, undefined, async (milliseconds) => { pauses.push(milliseconds); });
  assert.equal(attempts, 2);
  assert.deepEqual(pauses, [21_125]);
});

test("fails HTTP 400 once and preserves the supplier code and request ID with secrets redacted", async () => {
  const failure = {
    statusCode: 400, responseHeaders: { "x-request-id": "test-22" },
    responseBody: JSON.stringify({ error: { code: 400, status: "INVALID_ARGUMENT", message: "Bad function schema (Bearer abcdefgh1234)" } }),
  };
  let attempts = 0;
  await assert.rejects(withModelRetries(async () => {
    attempts++;
    throw failure;
  }, undefined, async () => {}), (error) => error === failure);
  assert.equal(attempts, 1);
  assert.match(describeError(failure), /400.*INVALID_ARGUMENT.*Bad function schema.*test-22/);
  assert.doesNotMatch(describeError(failure), /abcdefgh1234/);
});

test("preserves the diagnosis from an error event inside a provider stream", () => {
  const failure = new StreamProviderError({ statusCode: 400, code: 400, type: "INVALID_ARGUMENT",
    message: "Provider rejected this output (Bearer abcdefgh1234)" });
  assert.match(describeError(failure), /HTTP 400.*INVALID_ARGUMENT.*Provider rejected this output/);
  assert.doesNotMatch(describeError(failure), /abcdefgh1234/);
});

test("recognizes the generic provider stream failure without accepting normal HTTP 400 errors", () => {
  const args = { statusCode: 400, code: 400, type: "INVALID_ARGUMENT", message: "Request contains an invalid argument." };
  assert(isInvalidStreamArgument(new StreamProviderError(args)));
  assert(!isInvalidStreamArgument(args));
  assert(!isInvalidStreamArgument(new StreamProviderError({ ...args, message: "Missing function schema" })));
});

test("a socket failure after HTTP 200 retries the model step without replaying its tools", async () => {
  const failure = {
    statusCode: 200, message: "Failed to process successful response", isRetryable: true,
    responseHeaders: { "x-request-id": "stream-01" },
    cause: new TypeError("terminated", { cause: Object.assign(new Error("other side closed"), { code: "UND_ERR_SOCKET" }) }),
  };
  const notices: string[] = [];
  let attempts = 0, executions = 0;
  const execute = await withModelRetries(async () => {
    if (++attempts === 1) throw failure;
    return () => ++executions;
  }, (_, error) => notices.push(describeError(error)), async () => {});
  execute();
  assert.deepEqual([attempts, executions, notices.length], [2, 1, 1]);
  assert.match(notices[0], /模型响应中断.*HTTP 200.*UND_ERR_SOCKET.*stream-01/);
});

test("invalid successful responses stay terminal and do not expose response content", async () => {
  const failure = {
    statusCode: 200, message: "Failed to process successful response", responseBody: JSON.stringify({ message: "private-response" }),
    cause: { name: "AI_TypeValidationError", message: "private-output" },
  };
  let attempts = 0;
  await assert.rejects(withModelRetries(async () => {
    attempts++;
    throw failure;
  }, undefined, async () => {}), (error) => error === failure);
  assert.equal(attempts, 1);
  assert.match(describeError(failure), /模型响应格式无效.*HTTP 200/);
  assert.doesNotMatch(describeError(failure), /private/);
});

test("explicit rejection still takes precedence over a nested transport code", async () => {
  const failure = { statusCode: 400, cause: { code: "ECONNRESET" }, isRetryable: true };
  let attempts = 0;
  await assert.rejects(withModelRetries(async () => {
    attempts++;
    throw failure;
  }, undefined, async () => {}), (error) => error === failure);
  assert.equal(attempts, 1);
});
