import * as T from 'three';
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js';
import { VRMLoaderPlugin, VRMUtils } from '@pixiv/three-vrm';

// Accept self-contained binary avatars only. Never fetch model-supplied URLs.
function inspect(buffer) {
  const view = new DataView(buffer);
  const size = view.getUint32(12,true);
  if (view.getUint32(0,true)!==0x46546c67 || view.getUint32(4,true)!==2 ||
      view.getUint32(8,true)!==buffer.byteLength || size>8*1024*1024) throw Error();
  const doc = JSON.parse(new TextDecoder().decode(new Uint8Array(buffer,20,size)));
  if (!(doc.extensions?.VRMC_vrm || doc.extensions?.VRM) ||
      doc.buffers?.length!==1 || doc.buffers[0].uri || doc.images?.some(i=>i.uri) ||
      doc.nodes.length>4096 || (doc.images?.length||0)>96 ||
      doc.accessors.some(a=>!Number.isSafeInteger(a.count)||a.count<1) ||
      doc.accessors.reduce((n,a)=>n+a.count,0)>12000000 ||
      doc.meshes.reduce((n,m)=>n+m.primitives.length,0)>2048 ||
      doc.nodes.some(n=>n.extensions?.EXT_mesh_gpu_instancing) ||
      doc.bufferViews.some(v=>v.extensions?.EXT_meshopt_compression)) throw Error();
  const parents = new Set();
  for (const n of doc.nodes) for (const child of n.children||[]) {
    if (parents.has(child) || !doc.nodes[child]) throw Error();
    parents.add(child);
  }
  function visit(index,depth) {
    if (depth>128) throw Error();
    for(const child of doc.nodes[index].children||[]) visit(child,depth+1);
  }
  for(const scene of doc.scenes) for(const root of scene.nodes) visit(root,0);
}

export function mount(host) {
  if (!host?.isConnected || host.avatar) return;
  const canvas=host.querySelector('canvas'), note=host.querySelector('output');
  const controller = new AbortController();
  const opts={signal:controller.signal};
  const scene = new T.Scene();
  const camera = new T.PerspectiveCamera(29,1,.01,100);
  const key=new T.DirectionalLight(0xfff1de,2.1);
  key.position.set(-2,4,4);
  const rim=new T.DirectionalLight(0xa6fff1,2.4);
  rim.position.set(1,2,-3);
  scene.add(key,rim,new T.HemisphereLight(0xfff6ee,0xe7d8ff,1.9));
  let renderer, vrm, loading=false, frame=0, last=0, gesture='', start=0, height=1, builtin=false;
  const reduce=matchMedia('(prefers-reduced-motion: reduce)');
  function dispose() {
    controller.abort();
    cancelAnimationFrame(frame);
    observer.disconnect();
    resize.disconnect();
    if(vrm) VRMUtils.deepDispose(vrm.scene);
    renderer?.dispose();
    renderer?.forceContextLoss();
    delete host.dataset.ready;
    delete host.dataset.gesture;
    delete host.avatar;
  }
  const observer=new MutationObserver(()=>{ if(!canvas.isConnected) dispose(); });
  observer.observe(document.body,{childList:true,subtree:true});
  const resize=new ResizeObserver(()=>{
    const w=canvas.clientWidth,h=canvas.clientHeight;
    if(!renderer || !w || !h)return;
    renderer.setSize(w,h,false);
    camera.aspect=w/h;
    camera.updateProjectionMatrix();
    draw();
  });
  const bone=name=>vrm.humanoid.getNormalizedBoneNode(name);
  function pose(name,x,y,z) { bone(name)?.rotation.set(x,y,z,'YXZ'); }
  function play(action) {
    if (!vrm) return;
    if(!['wave','nod','shake','bow','cheer','smile'].includes(action))return;
    gesture=action;
    start=performance.now();
    host.dataset.gesture=action;
    draw();
  }
  host.avatar={dispose,play};
  function draw(){
    if(!frame && vrm && !document.hidden && canvas.clientWidth)frame=requestAnimationFrame(tick);
  }
  function tick(now){
    frame=0;
    if(document.hidden || !canvas.clientWidth || !vrm)return;
    const speaking=host.dataset.speaking==='true';
    const dt=(now-last)/1000;
    if(dt<1/(gesture || speaking?30:18)){draw();return;}
    last=now;
    const t=now/1000, elapsed=(now-start)/1000;
    const progress=Math.min(1,elapsed/2.1);
    const blend=Math.min(1,progress*5,(1-progress)*5);
    const strength=blend*blend*(3-2*blend);
    if(progress===1){gesture='';delete host.dataset.gesture;}
    const amount=name=>gesture===name?strength:0;
    const sway=reduce.matches?0:Math.sin(t*1.95);
    const blink=reduce.matches?0:Math.max(0,1-Math.abs(t%4.17-2)*12);
    const voice=speaking ? .22+.46*Math.abs(Math.sin(t*13)*Math.cos(t*7)):0;
    const happy=Math.max(amount('smile'),amount('cheer'),amount('wave')*.65);
    const wave=amount('wave'), beat=Math.sin(elapsed*9);
    pose('spine',.36*amount('bow')+.014*sway,0,.032*wave);
    pose('head',.025*sway+.21*amount('nod')*Math.sin(elapsed*7)+.22*amount('bow'),
      .035*sway+.32*amount('shake')*beat,.075*happy);
    for(const side of ['left','right']){
      const s=side==='right'?-1:1, w=s<0?wave:0;
      pose(side+'UpperArm',0,-s*.13,s*(-1.32+w*1.46+amount('cheer')*2.35));
      pose(side+'LowerArm',0,-s*(.12+w*.12),s*(w*(1.32+.34*beat)+amount('cheer')*.21));
      pose(side+'Hand',0,0,s*w*(.19+.23*beat));
      if(builtin) {
        const eye=vrm.scene.getObjectByName('eye'+side);
        eye.scale.y=.064*(1-.93*blink-.15*happy*(1-blink));
        vrm.scene.getObjectByName('shine'+side).visible=blink<.5;
      }
    }
    if(builtin) vrm.scene.getObjectByName('muzzle').scale.y=.014+.052*voice;
    for(const [name,value] of [['aa',voice],['blink',blink],['happy',happy]]) vrm.expressionManager?.setValue(name,value);
    vrm.update(Math.min(.05,dt));
    camera.position.set(0,height*.55,height*Math.max(2.18,1.96/camera.aspect));
    renderer.render(scene,camera);
    if(!reduce.matches || speaking || gesture) draw();
  }
  async function load(file) {
    if(loading)return;
    loading=true;
    note.textContent='Загружаю VRM…';
    let candidate;
    try {
      if(file && (!/\.vrm$/i.test(file.name)||file.size>32*1024*1024)) throw Error();
      const bytes=file?await file.arrayBuffer():Uint8Array.from(atob(BUILTIN_CAT),c=>c.charCodeAt(0)).buffer;
      inspect(bytes);
      const manager=new T.LoadingManager();
      manager.setURLModifier(url=>{if(!url.startsWith('blob:'))throw Error();return url;});
      const loader=new GLTFLoader(manager);
      loader.register(parser=>new VRMLoaderPlugin(parser));
      const asset=await loader.parseAsync(bytes,'');
      candidate=asset.scene;
      const model=asset.userData.vrm;
      if(!model || controller.signal.aborted)throw Error();
      VRMUtils.rotateVRM0(model);
      model.scene.updateMatrixWorld(true);
      const bounds=new T.Box3().setFromObject(model.scene);
      const size=bounds.max.y-bounds.min.y;
      if(!(size>.01 && size<30))throw Error();
      if(vrm){scene.remove(vrm.scene);VRMUtils.deepDispose(vrm.scene);}
      vrm=model;
      builtin=!file;
      height=size;
      model.scene.position.y-=bounds.min.y;
      scene.add(model.scene);
      candidate=null;
      host.dataset.ready='true';
      host.dataset.model=builtin?'cat':'custom';
      note.textContent='';
      if(!reduce.matches)play('wave'); else draw();
    }catch{
      if(candidate)VRMUtils.deepDispose(candidate);
      note.textContent='Не удалось открыть VRM. Нужна автономная модель до 32 МБ.';
    }finally{loading=false;}
  }
  try {
    renderer=new T.WebGLRenderer({canvas,alpha:true,antialias:true,powerPreference:'low-power'});
    renderer.setPixelRatio(Math.min(1.5,devicePixelRatio));
  }catch{note.textContent='Для 3D нужен WebGL 2. Проверьте аппаратное ускорение.';return;}
  resize.observe(canvas);
  document.addEventListener('visibilitychange',draw,opts);
  reduce.addEventListener('change',draw,opts);
  host.addEventListener('live-gesture',event=>play(event.detail),opts);
  host.addEventListener('live-phase',draw,opts);
  host.querySelector('input').addEventListener('change',event=>{
    const file=event.target.files?.[0];
    if(file)load(file);
    event.target.value='';
  },opts);
  host.querySelector('[data-reset]').addEventListener('click',()=>load(),opts);
  host.querySelector('[data-wave]').addEventListener('click',()=>play('wave'),opts);
  load();
}
