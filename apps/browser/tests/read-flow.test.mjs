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
test('referencias ausentes y presupuestos no se convierten en datos vacíos correctos',async()=>{
  const missing=await executeReadFlow(flow(),{},async()=>({status:'ok',data:{}}));assert.equal(missing.status,'execution_failed');assert.equal(missing.data,undefined);
  const large=await executeReadFlow(flow(),{},async name=>name==='list'?{status:'ok',data:{items:[{id:'a'}]}}:{status:'ok',data:'x'.repeat(100001)});
  assert.equal(large.status,'response_too_large');assert.equal(large.data,undefined);
});
