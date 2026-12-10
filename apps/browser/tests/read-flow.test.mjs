import test from 'node:test';
import assert from 'node:assert/strict';
import {executeReadFlow} from '../src/read-flow.mjs';
const flow=()=>({calls:[{name:'list',function:'list',arguments:{}},{name:'details',function:'detail',foreach:{from:'/steps/list/data/items',max_items:2},arguments:{id:{from:'/item/id'}}}],output:{items:{from:'/steps/details/data'}}});
test('una lectura interna fallida no entrega un informe parcialmente exitoso',async()=>{
  const calls=[];
  const result=await executeReadFlow(flow(),{},async(name,args)=>{
    calls.push([name,args]);if(name==='list')return{status:'ok',data:{items:[{id:'a'},{id:'b'}]}};
    return args.id==='a'?{status:'ok',data:'first'}:{status:'authentication_required',login_url:'https://example.com/login'};
  });
  assert.equal(result.status,'authentication_required');assert.equal(result.data,undefined);assert.equal(calls.length,3);
});
test('cancelar entre elementos detiene las lecturas restantes y conserva el truncamiento',async()=>{
  const controller=new AbortController();let details=0;
  const result=await executeReadFlow(flow(),{},async name=>{
    if(name==='list')return{status:'ok',data:{items:[{id:'a'},{id:'b'}]}};
    details++;controller.abort();return{status:'ok',data:'first'};
  },controller.signal);
  assert.equal(result.status,'cancelled');assert.equal(details,1);
  const truncated=await executeReadFlow(flow(),{},async name=>name==='list'?{status:'ok',data:{items:[{id:'a'}]}}:{status:'ok',data:'partial',truncated:true});
  assert.equal(truncated.status,'ok');assert.equal(truncated.truncated,true);
});
test('una composición conserva el paso y el plazo del fallo de una lectura interna',async()=>{
  const blocked_near_failure=[{origin:'https://portal.invalid',path:'/detail',method:'POST',resource_type:'xhr',phase:'interaction'}];
  const result=await executeReadFlow(flow(),{},async(name,args)=>{
    if(name==='list')return{status:'ok',data:{items:[{id:'a'},{id:'b'}]}};
    if(args.id==='a')return{status:'ok',data:'first'};
    return{status:'timeout',diagnostic:{code:'timeout',step_index:3,step_action:'wait',step_stage:'wait_condition',timeout_ms:800,
      blocked_since_action:1,blocked_near_failure}};
  });
  const {code,flow_step,item_index,step_index,step_action,step_stage,timeout_ms}=result.diagnostic;
  assert.deepEqual({code,flow_step,item_index,step_index,step_action,step_stage,timeout_ms},
    {code:'timeout',flow_step:2,item_index:2,step_index:3,step_action:'wait',step_stage:'wait_condition',timeout_ms:800});
  assert.equal(result.diagnostic.blocked_since_action,1);
  assert.deepEqual(result.diagnostic.blocked_near_failure,blocked_near_failure);
});
test('referencias ausentes y presupuestos no se convierten en datos vacíos correctos',async()=>{
  const missing=await executeReadFlow(flow(),{},async()=>({status:'ok',data:{}}));assert.equal(missing.status,'execution_failed');assert.equal(missing.data,undefined);
  const large=await executeReadFlow(flow(),{},async name=>name==='list'?{status:'ok',data:{items:[{id:'a'}]}}:{status:'ok',data:'x'.repeat(100001)});
  assert.equal(large.status,'response_too_large');assert.equal(large.data,undefined);
});

test('divide los 52 cuerpos del patrón del trabajo 104 y conserva un cursor verificable',async()=>{
  const fn=flow();
  fn.calls[1].foreach.max_items=8;
  fn.batch={step:'details',identity:'/id',cursor_parameter:'page',next:{from:'/steps/list/data/next'}};
  const pages=[Array.from({length:50},(_,i)=>({id:String(i+1)})),[{id:'51'},{id:'52'}]];
  const call=async(name,args)=>name==='list'
    ? {status:'ok',data:{items:pages[args.page-1],next:args.page<2}}
    : {status:'ok',data:'x'.repeat(11000)};
  fn.calls[0].arguments.page={from:'/input/page'};
  let progress={cursor:1,offset:0}, ids=[];
  for(let i=0;i<8;i++){
    const result=await executeReadFlow(fn,{page:1},call,undefined,progress);
    assert.equal(result.status,'ok');
    ids.push(...result.checkpoint.identities);
    progress=result.checkpoint.next;
  }
  assert.equal(progress,null);
  assert.deepEqual(ids,pages.flat().map(item=>item.id));
});

test('reduce el lote por tamaño y mantiene el punto donde retomar',async()=>{
  const fn=flow();
  fn.batch={step:'details',identity:'/id'};
  const invoke=async(name,args)=>name==='list'
    ? {status:'ok',data:{items:[{id:'a'},{id:'b'}]}}
    : {status:'ok',data:args.id.repeat(60000)};
  const first=await executeReadFlow(fn,{},invoke,undefined,{offset:0});
  assert.deepEqual(first.checkpoint.identities,['a']);
  const second=await executeReadFlow(fn,{},invoke,undefined,first.checkpoint.next);
  assert.deepEqual(second.checkpoint,{identities:['b'],next:null});
});
