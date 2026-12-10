// Composición acotada de lecturas: sin código del modelo ni dependencias recursivas.
const flowObject = value => value !== null && typeof value === 'object' && !Array.isArray(value);
const flowId = value => typeof value === 'string' && /^[a-z][a-z0-9_]{0,63}$/.test(value);
function flowInvalid() { throw Object.assign(new Error('invalid_plugin'), {code:'invalid_plugin'}); }
function flowKeys(value, allowed, required = []) {
  if (!flowObject(value) || Object.keys(value).some(key => !allowed.includes(key)) || required.some(key => !Object.hasOwn(value,key))) flowInvalid();
}
function flowTokens(pointer) {
  if (typeof pointer !== 'string' || pointer.length > 500 || !pointer.startsWith('/') || /~(?![01])/u.test(pointer) || pointer.includes('\0')) flowInvalid();
  return pointer.slice(1).split('/').map(token=>token.replace(/~1/g,'/').replace(/~0/g,'~'));
}
function flowReference(value, names, item, output = false) {
  flowKeys(value,['from','optional'],['from']);
  if (value.optional !== undefined && typeof value.optional !== 'boolean') flowInvalid();
  const tokens=flowTokens(value.from);
  if (tokens[0]==='steps') { if (!names.has(tokens[1])) flowInvalid(); }
  else if (output || !(tokens[0]==='input' || (item && tokens[0]==='item'))) flowInvalid();
  return tokens;
}
export function validateReadFlow(manifest, fn, readable) {
  if (fn.path!=='/' || fn.result_type!=='object' || !Array.isArray(fn.calls) || !fn.calls.length || fn.calls.length>20 ||
      !flowObject(fn.output) || !Object.keys(fn.output).length || Object.keys(fn.output).length>20) flowInvalid();
  const names=new Set(), used=new Set();
  const reference=(value,item=false,output=false)=>{
    const tokens=flowReference(value,names,item,output);
    if (tokens[0]==='input') {
      if (tokens.length!==2 || !Object.hasOwn(fn.parameters,tokens[1])) flowInvalid();
      used.add(tokens[1]);
    }
    return tokens;
  };
  for (const call of fn.calls) {
    flowKeys(call,['name','function','arguments','foreach'],['name','function','arguments']);
    const target=manifest.functions.find(candidate=>candidate.name===call.function);
    if (!flowId(call.name) || names.has(call.name) || !target || target.transport==='read_flow' || !readable(target) || !flowObject(call.arguments)) flowInvalid();
    if (call.foreach !== undefined) {
      flowKeys(call.foreach,['from','max_items'],['from','max_items']);
      if (reference({from:call.foreach.from})[0]!=='steps') flowInvalid();
      if (!Number.isSafeInteger(call.foreach.max_items) || call.foreach.max_items<1 || call.foreach.max_items>100) flowInvalid();
    }
    for (const [key,value] of Object.entries(call.arguments)) {
      if (!flowId(key)) flowInvalid();
      if (flowObject(value)) reference(value,call.foreach!==undefined);
      else if (!(value===null || typeof value==='boolean' || (typeof value==='number' && Number.isFinite(value)) || (typeof value==='string' && value.length<=4000 && !value.includes('\0')))) flowInvalid();
    }
    names.add(call.name);
  }
  for (const [key,value] of Object.entries(fn.output)) {
    if (!flowId(key)) flowInvalid();
    reference(value,false,true);
  }
  if (Object.keys(fn.parameters).some(key=>!used.has(key))) flowInvalid();
}
export function readDefinitionSignature(manifest, fn) {
  if (fn.transport!=='read_flow') return JSON.stringify(fn);
  const names=[...new Set(fn.calls.map(call=>call.function))].sort();
  return JSON.stringify([fn,...names.map(name=>manifest.functions.find(candidate=>candidate.name===name))]);
}
function flowValue(reference, scope) {
  let value=scope;
  for (const token of flowTokens(reference.from)) {
    if (value===null || typeof value!=='object' || !Object.hasOwn(value,token)) {
      if (reference.optional===true) return undefined;
      throw Object.assign(new Error('reference_missing'),{code:'reference_missing'});
    }
    value=value[token];
  }
  return value;
}
export async function executeReadFlow(fn, args, invoke, signal) {
  const checked=structuredClone(fn), scope={input:structuredClone(args),steps:Object.create(null)};
  let count=0, active=null, flowStep, itemIndex, stage='reference', truncated=false;
  const failure=(status='execution_failed',extra={})=>({status,diagnostic:{code:'program_error',phase:'read',stage,
    step_name:active,flow_step:flowStep,item_index:itemIndex,...extra},message:'No se completó la composición de lecturas.'});
  const call=async (step,item)=>{
    if (signal?.aborted) throw Object.assign(new Error('cancelled'),{code:'cancelled'});
    if (++count>200) throw Object.assign(new Error('read_limit'),{code:'read_limit'});
    stage='reference';
    const values=Object.fromEntries(Object.entries(step.arguments).map(([key,value])=>[key,flowObject(value)?flowValue(value,{...scope,item}):value]).filter(([,value])=>value!==undefined));
    stage='call';
    const result=await invoke(step.function,values);
    if (result.status!=='ok') throw Object.assign(new Error('child_failed'),{child:result});
    truncated ||= result.truncated===true;
    return result.data;
  };
  try {
    for (const [index,step] of checked.calls.entries()) {
      active=step.name;
      flowStep=index+1;
      itemIndex=undefined;
      if (signal?.aborted) return {status:'cancelled'};
      if (step.foreach===undefined) scope.steps[step.name]={data:await call(step)};
      else {
        stage='reference';
        const items=flowValue({from:step.foreach.from},scope);
        if (!Array.isArray(items)) throw new Error('collection_required');
        const selected=items.slice(0,step.foreach.max_items), data=[];
        for (const [index,item] of selected.entries()) {
          itemIndex=index+1;
          data.push({item,data:await call(step,item)});
          if (Buffer.byteLength(JSON.stringify(data))>1024*1024) throw new Error('working_limit');
        }
        scope.steps[step.name]={data,input_count:items.length,processed_count:selected.length,limited:selected.length<items.length};
      }
      if (Buffer.byteLength(JSON.stringify(scope.steps))>1024*1024) throw new Error('working_limit');
    }
    if (signal?.aborted) return {status:'cancelled'};
    stage='output';
    flowStep=itemIndex=undefined;
    const data=Object.fromEntries(Object.entries(checked.output).map(([key,value])=>[key,flowValue(value,scope)]).filter(([,value])=>value!==undefined));
    if (Buffer.byteLength(JSON.stringify(data))>100000) return failure('response_too_large');
    return {status:'ok',data,truncated};
  } catch (error) {
    if (error.code==='cancelled' || signal?.aborted) return {status:'cancelled'};
    if (error.child) {
      const child=error.child.diagnostic ?? {};
      const result=failure(error.child.status,{
        code:child.code || 'program_error',cause:child.cause || error.child.status,
        step_index:child.step_index,step_action:child.step_action,step_stage:child.step_stage ?? child.stage,
        timeout_ms:child.timeout_ms,actionability:child.actionability,
        blocked_since_action:child.blocked_since_action,blocked_near_failure:child.blocked_near_failure,
      });
      if (error.child.login_url) result.login_url=error.child.login_url;
      return result;
    }
    return failure();
  }
}
