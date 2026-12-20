// Original VRM 1.0 companion. Rigid pieces are parented to the humanoid bones.
import * as T from 'three';
import { GLTFExporter } from 'three/addons/exporters/GLTFExporter.js';

export async function cat() {
  globalThis.FileReader = class {
    async readAsArrayBuffer(blob) {
      this.result = await blob.arrayBuffer();
      this.onloadend();
    }
  };
  const scene = new T.Scene(), bones = [], materials = new Map();
  const sphere = new T.SphereGeometry(1, 24, 16);
  const cone = new T.ConeGeometry(1, 2, 20);
  const fur = 0xffa552, cream = 0xffedce, ink = 0x302336, mint = 0x42c8a4, dark = 0x1b5459;
  function bone(parent, name, x, y, z=0) {
    const node = new T.Group();
    node.name = name;
    node.position.set(x,y,z);
    parent.add(node);
    bones.push(name);
    return node;
  }
  function part(parent, color, x,y,z, a,b,c, name='', geo=sphere) {
    if (!materials.has(color)) materials.set(color,new T.MeshStandardMaterial({color,roughness:.72}));
    const m = new T.Mesh(geo,materials.get(color));
    m.name=name;
    m.position.set(x,y,z);
    m.scale.set(a,b,c);
    parent.add(m);
    return m;
  }
  const hips=bone(scene,'hips',0,.46), spine=bone(hips,'spine',0,.09);
  const chest=bone(spine,'chest',0,.2), neck=bone(chest,'neck',0,.14);
  const head=bone(neck,'head',0,.24);
  part(hips,dark,0,.01,0,.217,.15,.154);
  part(spine,mint,0,.11,0,.237,.242,.174);
  part(chest,dark,0,.105,0,.265,.094,.218);
  part(chest,mint,0,.068,.015,.264,.09,.221);
  part(chest,cream,0,-.015,.169,.052,.059,.02);
  part(chest,dark,0,-.014,.188,.024,.027,.009);
  part(head,fur,0,.01,0,.368,.306,.287);
  part(head,cream,0,-.09,.084,.33,.2,.208);
  part(head,ink,0,-.059,.293,.031,.019,.016);
  part(head,ink,0,-.12,.294,.044,.014,.012,'muzzle');
  for(const s of [-1,1]) {
    const side=s<0?'right':'left';
    const thigh=bone(hips,side+'UpperLeg',s*.105,-.04);
    const leg=bone(thigh,side+'LowerLeg',0,-.17);
    const foot=bone(leg,side+'Foot',0,-.16,.025);
    part(thigh,dark,0,-.07,0,.104,.15,.106);
    part(leg,fur,0,-.04,0,.085,.12,.086);
    part(foot,cream,0,.01,.015,.108,.085,.145);
    const arm=bone(chest,side+'UpperArm',s*.195,.015);
    const elbow=bone(arm,side+'LowerArm',s*.214,0);
    const paw=bone(elbow,side+'Hand',s*.186,0);
    part(arm,mint,s*.081,0,0,.163,.099,.098);
    part(elbow,fur,s*.075,0,0,.126,.069,.069);
    part(elbow,dark,s*.015,0,0,.051,.081,.082);
    part(paw,cream,s*.045,0,0,.109,.087,.075);
    part(paw,0xff9189,s*.047,-.013,.071,.036,.034,.01);
    for(const n of [-1,0,1]) part(paw,0xff9189,s*.05+n*.034,.037,.064,.012,.014,.009);
    part(head,fur,s*.225,.244,-.018,.151,.194,.113,'',cone).rotation.z=-s*.32;
    part(head,0xff998b,s*.238,.27,.046,.09,.122,.064,'',cone).rotation.z=-s*.32;
    part(head,ink,s*.137,.01,.265,.044,.064,.026,'eye'+side);
    part(head,0xffffff,s*.126,.034,.287,.013,.017,.007,'shine'+side);
    part(head,0xff9f90,s*.213,-.064,.244,.042,.019,.011).rotation.y=s*.4;
    part(head,0xc66a39,s*.064,.204,.188,.019,.069,.02).rotation.x=-.76;
    part(head,dark,s*.35,.011,-.01,.058,.116,.111);
    part(head,mint,s*.388,.015,-.004,.036,.086,.084);
  }
  const exporter = new GLTFExporter();
  exporter.register(writer=>({afterParse(){
    const doc=writer.json;
    const humanBones=Object.fromEntries(bones.map(name=>[name,{node:doc.nodes.findIndex(n=>n.name===name)}]));
    doc.extensions={VRMC_vrm:{specVersion:'1.0',meta:{name:'Xopilot • Рыжик',authors:['Xopilot'],licenseUrl:'https://vrm.dev/licenses/1.0/'},humanoid:{humanBones}}};
    writer.extensionsUsed.VRMC_vrm=true;
  }}));
  return Buffer.from(await exporter.parseAsync(scene,{binary:true,trs:true})).toString('base64');
}
