// Run after building the desktop with --features custom-protocol, daemon and Agent.
// The extra browser arguments are confined to a fresh, synthetic desktop instance.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { copyFile, cp, mkdir, mkdtemp, readdir, writeFile } from "node:fs/promises";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import { setTimeout as wait } from "node:timers/promises";
import { chromium } from "playwright-core";
export async function desktopFixture(portable){
  const base=resolve("../../target/hh-validation");
  await mkdir(base,{recursive:true});
  const root=await mkdtemp(join(base,"windows-"));
  const bin=join(root,"portable");
  if (portable) {
    const source = resolve(portable);
    const entries = await readdir(source);
    assert.ok(entries.includes("humhum-desktop.exe") && entries.includes("humhum-daemon.exe"));
    assert.ok(!entries.some(name => /^(data|projects|portable\.flag)$/i.test(name)), "Use a clean release folder");
    await cp(source, bin, { recursive: true, force: false, errorOnExist: true });
  } else {
    await mkdir(bin);
    for(const name of ["humhum-desktop.exe","humhum-daemon.exe"])await copyFile(resolve("../../target/debug",name),join(bin,name));
    await copyFile(resolve("../../target/humhum-agent/humhum-agent.exe"),join(bin,"humhum-agent.exe"));
  }
  await writeFile(join(bin,"portable.flag"),"");
  console.log("Smoke fixture",root);
  const issues=[];
  const started=[];
  const env={...process.env};
  for(const key of ["HUMHUM_DAEMON_ADDR","HUMHUM_CONFIG_DIR","WEBVIEW2_USER_DATA_FOLDER","WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"])delete env[key];
  async function poll(fn,ms=35000){
    const until=Date.now()+ms;let last;
    while(Date.now()<until){try{const result=await fn();if(result)return result;}catch(e){last=e;}await wait(150);}
    throw new Error("Timed out waiting for "+String(fn).slice(0,120)+" "+String(last??""));
  }
  async function start(folder,project,forward=false,{loadWorkspace=true}={}){
    const server=createServer().listen(0,"127.0.0.1");
    await once(server,"listening");const port=server.address().port;server.close();
    const child=spawn(join(folder,"humhum-desktop.exe"),["--headless",...(project?[project]:[])],{cwd:root,windowsHide:true,env:{...env,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:"--remote-debugging-port="+port+" --remote-debugging-address=127.0.0.1"}});
    started.push(child);
    child.stderr.on("data",d=>console.error(String(d).slice(0,270)));
    const closed=once(child,"exit");
    if(forward){const [code]=await closed;assert.equal(code,0);return;}
    const host="http://127.0.0.1:"+port;
    await poll(async()=>child.exitCode!==null|| (await fetch(host+"/json/version")).ok);
    assert.equal(child.exitCode,null);
    const browser=await chromium.connectOverCDP(host);
    const context=browser.contexts()[0];
    const page=await poll(()=>context.pages()[0]);
    page.on("pageerror",e=>issues.push(e.message));
    const call=(method,args={})=>page.evaluate(([cmd,args])=>window.__TAURI_INTERNALS__.invoke(cmd,args),[method,args]);
    await page.waitForFunction(()=>!!window.__TAURI_INTERNALS__?.invoke);
    if(loadWorkspace)await poll(()=>call("get_workspace"));
    async function close(){
      await page.evaluate(()=>window.__TAURI_INTERNALS__.invoke("plugin:window|close",{label:"main"})).catch(()=>{});
      await poll(()=>child.exitCode!==null,18000);
      await closed;await browser.close();
    }
    return {page,call,context,close};
  }
  return {base,root,bin,issues,started,start,poll};
}
