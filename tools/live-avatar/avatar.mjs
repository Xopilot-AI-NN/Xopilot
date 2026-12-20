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
  const actions=['wave','nod','shake','bow','cheer','smile','wink','laugh','surprise','sad','angry','think','shrug','dance','clap','look_left','look_right','stretch'];
  const weights=new Map();
  // Work in the normalized humanoid frame. The forearm must compensate
  // for the shoulder rotation to bring both palms to the centre plane.
  const axis=new T.Vector3(), direction=new T.Vector3();
  const shoulder=new T.Quaternion(), forearm=new T.Quaternion();
  function clapPose(side,s,weight,contact){
    const upper=bone(side+'UpperArm'), lower=bone(side+'LowerArm');
    if(!upper || !lower)return;
    axis.set(s,0,0);
    shoulder.setFromUnitVectors(axis,direction.set(s*(.36-.36*contact),-.54,.84).normalize());
    forearm.setFromUnitVectors(axis,direction.set(-s*(.25+.55*contact),.34,.83-.33*contact).normalize());
    upper.quaternion.slerp(shoulder,weight);
    lower.quaternion.slerp(shoulder.invert().multiply(forearm),weight);
  }
  let attention=0, pondering=0, speech=0;
  function play(action) {
    if (!vrm) return;
    if(!actions.includes(action))return;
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
    const progress=Math.min(1,elapsed/(gesture==="dance"?4:2.1));
    const blend=Math.min(1,progress*5,(1-progress)*5);
    const strength=blend*blend*(3-2*blend);
    if(progress===1){gesture='';delete host.dataset.gesture;}
    // Fade the previous gesture out even when a new reaction interrupts it.
    const smooth=(from,to)=>T.MathUtils.damp(from,to,13,Math.min(dt,.1));
    for(const action of actions){
      const value=smooth(weights.get(action)||0,gesture===action?strength:0);
      weights.set(action,value<.001?0:value);
    }
    const amount=name=>weights.get(name);
    const motion=reduce.matches?0:1;
    attention=smooth(attention,motion*Number(host.dataset.listening==='true'));
    pondering=smooth(pondering,motion*Number(host.dataset.thinking==='true'));
    speech=smooth(speech,Number(speaking));
    const sway=motion*Math.sin(t*1.95);
    const blink=motion*Math.max(0,1-Math.abs((t+.25*Math.sin(t))%4.17-2)*10);
    const voice=speech*(.14+.62*Math.abs(Math.sin(t*13)*Math.cos(t*7)));
    const laugh=amount('laugh'), dance=amount('dance'), clap=amount('clap');
    const surprise=amount('surprise'), sad=amount('sad'), angry=amount('angry');
    const happy=Math.max(amount('smile'),amount('cheer'),amount('wave')*.65,laugh,clap*.7,dance*.7);
    const wave=amount('wave'), beat=Math.sin(t*9), groove=Math.sin(t*5);
    const think=Math.max(amount('think'),.45*pondering);
    const shrug=amount('shrug'), stretch=amount('stretch');
    const talk=motion*speech;
    const look=.55*(amount('look_left')-amount('look_right'));
    pose('spine',.36*amount('bow')+.014*sway+.06*attention+.09*sad-.1*stretch,
      dance*.21*groove,.032*wave+dance*.12*groove);
    pose('chest',.04*beat*laugh-.05*surprise,.05*talk*groove,.06*think);
    pose('head',.025*sway+.21*amount('nod')*Math.sin(t*7)+.22*amount('bow')+.18*sad-.14*surprise-.1*think+.04*talk*groove,
      .035*sway+.32*amount('shake')*beat+look+.18*think,.075*happy-.16*think+.08*attention+.13*shrug+.11*dance*groove);
    for(const side of ['left','right']){
      const s=side==='right'?-1:1, w=s<0?wave:0;
      const lift=s<0?talk*(.5+.5*groove):0;
      const palms=.5+.5*Math.cos(t*12);
      pose(side+'UpperArm',0,-s*(.13+.09*lift),
        s*(-1.32+w*1.46+amount('cheer')*2.35+stretch*2.66+shrug*.48+dance*(1.18+s*.52*groove)+.26*lift));
      pose(side+'LowerArm',0,-s*(.12+w*.12+shrug*.65+.42*lift),
        s*(w*(1.32+.34*beat)+amount('cheer')*.21+shrug*1.62+dance*.8+.3*lift));
      pose(side+'Hand',0,s*shrug*.7,s*(w*(.19+.23*beat)+dance*.27*groove));
      if(clap)clapPose(side,s,clap,palms);
      if(builtin) {
        const eye=vrm.scene.getObjectByName('eye'+side);
        const closed=Math.max(blink,s<0?amount('wink'):0,.8*laugh);
        eye.scale.y=.064*(1-.93*closed+(.23*surprise-.18*happy-.3*angry-.22*sad)*(1-closed));
        eye.rotation.z=s*(.32*angry-.26*sad);
        vrm.scene.getObjectByName('shine'+side).visible=closed<.5;
      }
    }
    if(builtin) vrm.scene.getObjectByName('muzzle').scale.y=.014+.052*voice+.022*surprise+.018*laugh;
    for(const [name,value] of [['aa',Math.max(voice,.45*laugh)],['blink',blink],['blinkRight',amount('wink')*(1-blink)],
      ['happy',happy],['sad',sad],['angry',angry],['surprised',surprise]]) vrm.expressionManager?.setValue(name,value);
    vrm.update(Math.min(.05,dt));
    camera.position.set(0,height*.55,height*Math.max(2.18,1.96/camera.aspect));
    renderer.render(scene,camera);
    if(!reduce.matches || speaking || gesture || speech>.001 || [...weights.values()].some(Boolean)) draw();
  }
  async function load(file) {
    if(loading)return;
    loading=true;
    note.textContent='Загружаю VRM…';
    let candidate;
    try {
      if(file && (!/\.vrm$/i.test(file.name)||!file.size||file.size>32*1024*1024)){
        note.textContent=!file.size?'Не удалось прочитать файл VRM.':file.size>32*1024*1024?'VRM превышает лимит 32 МБ.':'Выберите файл .vrm';
        return;
      }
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
      note.textContent='Не удалось открыть VRM. Проверьте формат VRM 0.x или 1.0 и встроенные текстуры.';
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
  // Dioxus Desktop substitutes a zero-byte path placeholder at window.click.
  // Keep this picker native so WebKit grants access to the selected bytes.
  const picker=host.querySelector('input');
  for(const type of ['click','input','change']){
    picker.addEventListener(type,event=>event.stopPropagation(),opts);
  }
  picker.addEventListener('change',event=>{
    const file=event.target.files?.[0];
    if(file)load(file);
    event.target.value='';
  },opts);
  host.querySelector('[data-reset]').addEventListener('click',()=>load(),opts);
  host.querySelector('[data-wave]').addEventListener('click',()=>play('wave'),opts);
  load();
}
