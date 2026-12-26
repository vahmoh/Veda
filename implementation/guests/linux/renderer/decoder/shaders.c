/*
 * SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
 * SPDX-License-Identifier: MIT
 *
 * What a shader must be before Mesa sees it.
 *
 * Mesa takes TGSI from compilers of its own, at its word: what reads a
 * shader (the scan of what it uses, the translation to NIR, softpipe's
 * interpreter) keeps what it declares in arrays of a fixed size, by the
 * numbers it gives, follows an operand to a register without asking whether
 * there is one, takes the innermost block for the kind that ends, and ends
 * the process at an opcode it does not know. Here that process is every
 * client's, and a client's shader may say anything. So what passes is what
 * Veda's OpenGL ES library writes (implementation/libraries/glsl/source/
 * tgsi.rs) and no more: its opcodes, on its kinds of registers, each of them
 * declared before the code and one the driver has room for; branches and
 * loops that end inside one another; and captured outputs one after the
 * other.
 */

#include <string.h>

#include "internal.h"

#include "tgsi/tgsi_exec.h"
#include "tgsi/tgsi_parse.h"

/* The most registers of the kinds that have few: inputs, outputs, system
 * values, samplers and their views, addresses. */
#define FEW PIPE_MAX_SHADER_INPUTS
/* The most temporaries and immediates: a register's number has 16 bits and
 * a sign, and vr_adapt_fragment_inputs adds a few of its own. */
#define MAX_REGISTERS (INT16_MAX - 8u)
/* The most vectors of a constant buffer: 64 KiB, as much as any driver
 * takes. */
#define MAX_VECTORS 4096u
/* The most components captured into one buffer: OpenGL ES's limit, which is
 * every driver's. */
#define MAX_CAPTURED 64u

_Static_assert(PIPE_MAX_SHADER_OUTPUTS <= FEW && PIPE_MAX_SAMPLERS <= FEW && PIPE_MAX_ATTRIBS <= FEW,
               "room for each kind's registers");

/* What passes between the stages (GENERIC), at most: Mesa numbers them from
 * 0 to 31, and Intel's GPUs give fragments 32 values, of which a point's
 * coordinates are one. */
#define MAX_VARYINGS 31

/* What each stage's inputs, outputs and system values may be, and how many
 * there are of each. A vertex shader's inputs are its vertex elements, and
 * nothing more. */
static const struct {
   uint8_t stage, file, name, count;
} meanings[] = {
   {MESA_SHADER_VERTEX, TGSI_FILE_SYSTEM_VALUE, TGSI_SEMANTIC_VERTEXID, 1},
   {MESA_SHADER_VERTEX, TGSI_FILE_SYSTEM_VALUE, TGSI_SEMANTIC_INSTANCEID, 1},
   {MESA_SHADER_VERTEX, TGSI_FILE_OUTPUT, TGSI_SEMANTIC_POSITION, 1},
   {MESA_SHADER_VERTEX, TGSI_FILE_OUTPUT, TGSI_SEMANTIC_PSIZE, 1},
   {MESA_SHADER_VERTEX, TGSI_FILE_OUTPUT, TGSI_SEMANTIC_GENERIC, MAX_VARYINGS},
   {MESA_SHADER_FRAGMENT, TGSI_FILE_INPUT, TGSI_SEMANTIC_GENERIC, MAX_VARYINGS},
   {MESA_SHADER_FRAGMENT, TGSI_FILE_INPUT, TGSI_SEMANTIC_POSITION, 1},
   {MESA_SHADER_FRAGMENT, TGSI_FILE_INPUT, TGSI_SEMANTIC_FACE, 1},
   {MESA_SHADER_FRAGMENT, TGSI_FILE_INPUT, TGSI_SEMANTIC_PCOORD, 1},
   {MESA_SHADER_FRAGMENT, TGSI_FILE_OUTPUT, TGSI_SEMANTIC_COLOR, PIPE_MAX_COLOR_BUFS},
   {MESA_SHADER_FRAGMENT, TGSI_FILE_OUTPUT, TGSI_SEMANTIC_POSITION, 1},
};

/* A branch or a loop the code is in. */
struct block {
   enum { BRANCH, OTHERWISE, LOOP } kind;
   /* A branch's: the instruction it says it goes on with. */
   unsigned target;
};

/* A shader, as far as it has been read. */
struct reading {
   const struct vr_device *dev;
   mesa_shader_stage stage;
   /* The registers it has declared: of the kinds with few, which; of the
    * others how many, from 0 on (constants of each buffer). */
   bool has[TGSI_FILE_COUNT][FEW];
   unsigned temporaries, immediates, constants[PIPE_MAX_CONSTANT_BUFFERS];
   /* The kind of texture each sampler view is (TGSI_TEXTURE_*). */
   unsigned views[FEW];
   /* Which of each of the `meanings` its registers have, a bit each, and of
    * those between the stages (GENERIC). */
   uint32_t given[ARRAY_SIZE(meanings)], varyings;
   /* The output that is the point's size, or -1. */
   int point_size;
   /* The instructions so far, and the blocks they are in. */
   unsigned instructions;
   struct block in[TGSI_EXEC_MAX_COND_NESTING + TGSI_EXEC_MAX_LOOP_NESTING];
   unsigned depth, branches, loops;
   /* The last instruction leaves its block (BRK), or was the last (END). */
   bool left, ended;
};

/* ---- Declarations ------------------------------------------------------- */

/* Whether registers may be what a declaration says, which none before are. */
static bool
meaning_ok(struct reading *r, const struct tgsi_full_declaration *d)
{
   unsigned index = d->Semantic.Index, count = d->Range.Last - d->Range.First + 1;
   for (unsigned m = 0; m < ARRAY_SIZE(meanings); m++) {
      if (meanings[m].stage != r->stage || meanings[m].file != d->Declaration.File ||
          meanings[m].name != d->Semantic.Name)
         continue;
      if (index >= meanings[m].count || count > meanings[m].count - index)
         return false;
      uint32_t bits = (uint32_t)(((1ull << count) - 1) << index);
      if (r->given[m] & bits)
         return false;
      r->given[m] |= bits;
      if (d->Semantic.Name == TGSI_SEMANTIC_GENERIC)
         r->varyings |= bits;
      if (r->stage == MESA_SHADER_VERTEX && d->Semantic.Name == TGSI_SEMANTIC_PSIZE)
         r->point_size = d->Range.First;
      return true;
   }
   return false;
}

static bool
declaration_ok(struct reading *r, const struct tgsi_full_declaration *d)
{
   const struct pipe_shader_caps *caps = &r->dev->screen->shader_caps[r->stage];
   unsigned file = d->Declaration.File, first = d->Range.First, last = d->Range.Last;
   /* Only constant buffers have a number beside the register's; and there
    * are no arrays of registers. */
   if (first > last || d->Declaration.Array || (d->Declaration.Dimension && file != TGSI_FILE_CONSTANT))
      return false;
   unsigned most;
   /* Whether it says what its registers are. */
   bool means = false;
   switch (file) {
   case TGSI_FILE_CONSTANT: {
      unsigned buffer = d->Declaration.Dimension ? d->Dim.Index2D : 0;
      if (buffer >= MIN2(caps->max_const_buffers, PIPE_MAX_CONSTANT_BUFFERS) || r->constants[buffer] || first ||
          last >= MAX_VECTORS)
         return false;
      r->constants[buffer] = last + 1;
      return true;
   }
   case TGSI_FILE_TEMPORARY:
      /* softpipe's interpreter has room for so many. */
      most = r->dev->import == VR_IMPORT_MEMORY ? TGSI_EXEC_NUM_TEMPS : MAX_REGISTERS;
      if (r->temporaries || first || last >= most)
         return false;
      r->temporaries = last + 1;
      return true;
   case TGSI_FILE_INPUT:
      means = r->stage == MESA_SHADER_FRAGMENT;
      most = means ? PIPE_MAX_SHADER_INPUTS : MIN2(caps->max_inputs, PIPE_MAX_ATTRIBS);
      break;
   case TGSI_FILE_OUTPUT:
      means = true;
      most = PIPE_MAX_SHADER_OUTPUTS;
      break;
   case TGSI_FILE_SYSTEM_VALUE:
      means = true;
      most = 2;
      break;
   case TGSI_FILE_SAMPLER:
   case TGSI_FILE_SAMPLER_VIEW:
      most = MIN2(caps->max_texture_samplers, PIPE_MAX_SAMPLERS);
      break;
   case TGSI_FILE_ADDRESS:
      most = 1;
      break;
   default:
      return false;
   }
   if (last >= most || (bool)d->Declaration.Semantic != means || (means && !meaning_ok(r, d)))
      return false;
   for (unsigned i = first; i <= last; i++) {
      if (r->has[file][i])
         return false;
      r->has[file][i] = true;
      if (file == TGSI_FILE_SAMPLER_VIEW)
         r->views[i] = d->SamplerView.Resource;
   }
   return true;
}

/* Those vr_adapt_fragment_inputs reads, and the one `gl` writes: the
 * translation to NIR ends the process at some others. */
static bool
property_ok(const struct reading *r, const struct tgsi_full_property *p)
{
   switch (p->Property.PropertyName) {
   case TGSI_PROPERTY_FS_COLOR0_WRITES_ALL_CBUFS:
   case TGSI_PROPERTY_FS_COORD_ORIGIN:
   case TGSI_PROPERTY_FS_COORD_PIXEL_CENTER:
      return r->stage == MESA_SHADER_FRAGMENT;
   default:
      return false;
   }
}

/* ---- Instructions ------------------------------------------------------- */

/* What an opcode is, of those `gl` writes. */
enum kind {
   UNKNOWN,
   /* A value from other values. */
   VALUE,
   /* What only fragments have: neighbours, and an end of their own. */
   FRAGMENTS,
   /* A value from a texture: the last source is its sampler. */
   LOOKUP,
   /* Where the code goes on. */
   FLOW,
};

static enum kind
kind_of(unsigned opcode)
{
   switch (opcode) {
   case TGSI_OPCODE_MOV:
   case TGSI_OPCODE_UARL:
   case TGSI_OPCODE_UCMP:
   /* Floats. */
   case TGSI_OPCODE_ADD:
   case TGSI_OPCODE_CEIL:
   case TGSI_OPCODE_COS:
   case TGSI_OPCODE_DIV:
   case TGSI_OPCODE_EX2:
   case TGSI_OPCODE_FLR:
   case TGSI_OPCODE_FRC:
   case TGSI_OPCODE_FSEQ:
   case TGSI_OPCODE_FSGE:
   case TGSI_OPCODE_FSLT:
   case TGSI_OPCODE_FSNE:
   case TGSI_OPCODE_LG2:
   case TGSI_OPCODE_MAD:
   case TGSI_OPCODE_MAX:
   case TGSI_OPCODE_MIN:
   case TGSI_OPCODE_MUL:
   case TGSI_OPCODE_POW:
   case TGSI_OPCODE_ROUND:
   case TGSI_OPCODE_RSQ:
   case TGSI_OPCODE_SIN:
   case TGSI_OPCODE_SQRT:
   case TGSI_OPCODE_SSG:
   case TGSI_OPCODE_TRUNC:
   /* Integers. */
   case TGSI_OPCODE_AND:
   case TGSI_OPCODE_IABS:
   case TGSI_OPCODE_IDIV:
   case TGSI_OPCODE_IMAX:
   case TGSI_OPCODE_IMIN:
   case TGSI_OPCODE_INEG:
   case TGSI_OPCODE_ISGE:
   case TGSI_OPCODE_ISHR:
   case TGSI_OPCODE_ISLT:
   case TGSI_OPCODE_ISSG:
   case TGSI_OPCODE_MOD:
   case TGSI_OPCODE_NOT:
   case TGSI_OPCODE_OR:
   case TGSI_OPCODE_SHL:
   case TGSI_OPCODE_UADD:
   case TGSI_OPCODE_UDIV:
   case TGSI_OPCODE_UMAD:
   case TGSI_OPCODE_UMAX:
   case TGSI_OPCODE_UMIN:
   case TGSI_OPCODE_UMOD:
   case TGSI_OPCODE_UMUL:
   case TGSI_OPCODE_USEQ:
   case TGSI_OPCODE_USGE:
   case TGSI_OPCODE_USHR:
   case TGSI_OPCODE_USLT:
   case TGSI_OPCODE_USNE:
   case TGSI_OPCODE_XOR:
   /* Between them. */
   case TGSI_OPCODE_F2I:
   case TGSI_OPCODE_F2U:
   case TGSI_OPCODE_I2F:
   case TGSI_OPCODE_U2F:
      return VALUE;
   case TGSI_OPCODE_DDX:
   case TGSI_OPCODE_DDY:
   case TGSI_OPCODE_KILL:
      return FRAGMENTS;
   case TGSI_OPCODE_TEX:
   case TGSI_OPCODE_TXB:
   case TGSI_OPCODE_TXB2:
   case TGSI_OPCODE_TXD:
   case TGSI_OPCODE_TXF:
   case TGSI_OPCODE_TXL:
   case TGSI_OPCODE_TXL2:
   case TGSI_OPCODE_TXQ:
      return LOOKUP;
   case TGSI_OPCODE_IF:
   case TGSI_OPCODE_UIF:
   case TGSI_OPCODE_ELSE:
   case TGSI_OPCODE_ENDIF:
   case TGSI_OPCODE_BGNLOOP:
   case TGSI_OPCODE_BRK:
   case TGSI_OPCODE_ENDLOOP:
   case TGSI_OPCODE_END:
      return FLOW;
   default:
      return UNKNOWN;
   }
}

/* Whether the code can go on as an instruction says: every branch names its
 * ELSE or ENDIF, every ELSE its ENDIF (the interpreter jumps there; anywhere
 * else it would loop for ever, or run past the end), what ends is the
 * innermost block, there are no more of them inside one another than the
 * interpreter's stacks hold, only a loop is left, and nothing follows what
 * leaves a block in it, or the end. */
static bool
flow_ok(struct reading *r, const struct tgsi_full_instruction *inst)
{
   unsigned opcode = inst->Instruction.Opcode, at = r->instructions;
   unsigned label = inst->Instruction.Label ? inst->Label.Label : 0;
   struct block *in = r->depth ? &r->in[r->depth - 1] : NULL;
   bool ends = opcode == TGSI_OPCODE_ELSE || opcode == TGSI_OPCODE_ENDIF || opcode == TGSI_OPCODE_ENDLOOP;
   if (r->ended || (r->left && !ends))
      return false;
   r->left = false;
   switch (opcode) {
   case TGSI_OPCODE_IF:
   case TGSI_OPCODE_UIF:
      if (r->branches == TGSI_EXEC_MAX_COND_NESTING)
         return false;
      r->branches++;
      r->in[r->depth++] = (struct block){BRANCH, label};
      return true;
   case TGSI_OPCODE_ELSE:
      if (!in || in->kind != BRANCH || in->target != at)
         return false;
      *in = (struct block){OTHERWISE, label};
      return true;
   case TGSI_OPCODE_ENDIF:
      if (!in || in->kind == LOOP || in->target != at)
         return false;
      r->branches--;
      r->depth--;
      return true;
   case TGSI_OPCODE_BGNLOOP:
      if (r->loops == TGSI_EXEC_MAX_LOOP_NESTING)
         return false;
      r->loops++;
      r->in[r->depth++] = (struct block){LOOP, 0};
      return true;
   case TGSI_OPCODE_ENDLOOP:
      if (!in || in->kind != LOOP)
         return false;
      r->loops--;
      r->depth--;
      return true;
   case TGSI_OPCODE_BRK:
      r->left = true;
      return r->loops > 0;
   case TGSI_OPCODE_END:
      r->ended = true;
      return !r->depth;
   default:
      return true;
   }
}

/* Whether an instruction may read a register. One a number computed at run
 * time chooses (ADDR[0]) is a constant: the drivers keep those inside the
 * buffer that is bound. */
static bool
source_ok(const struct reading *r, const struct tgsi_full_src_register *s)
{
   unsigned file = s->Register.File;
   if (s->Register.Index < 0 || (s->Register.Dimension && file != TGSI_FILE_CONSTANT))
      return false;
   if (s->Register.Indirect &&
       (file != TGSI_FILE_CONSTANT || s->Indirect.File != TGSI_FILE_ADDRESS || s->Indirect.Index ||
        s->Indirect.ArrayID || !r->has[TGSI_FILE_ADDRESS][0]))
      return false;
   unsigned index = s->Register.Index;
   switch (file) {
   case TGSI_FILE_CONSTANT: {
      int buffer = s->Register.Dimension ? s->Dimension.Index : 0;
      if (s->Register.Dimension && (s->Dimension.Indirect || s->Dimension.Dimension))
         return false;
      return buffer >= 0 && buffer < PIPE_MAX_CONSTANT_BUFFERS && index < r->constants[buffer];
   }
   case TGSI_FILE_TEMPORARY:
      return index < r->temporaries;
   case TGSI_FILE_IMMEDIATE:
      return index < r->immediates;
   case TGSI_FILE_INPUT:
   case TGSI_FILE_SYSTEM_VALUE:
      return index < FEW && r->has[file][index];
   default:
      return false;
   }
}

static bool
destination_ok(const struct reading *r, const struct tgsi_full_dst_register *d)
{
   unsigned file = d->Register.File;
   if (d->Register.Index < 0 || d->Register.Indirect || d->Register.Dimension)
      return false;
   unsigned index = d->Register.Index;
   switch (file) {
   case TGSI_FILE_TEMPORARY:
      return index < r->temporaries;
   case TGSI_FILE_OUTPUT:
   case TGSI_FILE_ADDRESS:
      return index < FEW && r->has[file][index];
   default:
      return false;
   }
}

/* Whether a lookup names a sampler (`s`) and its view, the view's kind of
 * texture, which OpenGL ES has, and at most one offset, a constant. Texels
 * are fetched by their place (TXF) only where OpenGL ES does: Intel's
 * compiler never ends at one of a shadow texture. */
static bool
lookup_ok(const struct reading *r, const struct tgsi_full_instruction *inst, const struct tgsi_full_src_register *s)
{
   int index = s->Register.Index;
   if (s->Register.File != TGSI_FILE_SAMPLER || s->Register.Indirect || s->Register.Dimension || index < 0 ||
       index >= FEW || !r->has[TGSI_FILE_SAMPLER][index] || !r->has[TGSI_FILE_SAMPLER_VIEW][index] ||
       r->views[index] != inst->Texture.Texture)
      return false;
   switch (inst->Texture.Texture) {
   case TGSI_TEXTURE_2D:
   case TGSI_TEXTURE_3D:
   case TGSI_TEXTURE_2D_ARRAY:
      break;
   case TGSI_TEXTURE_CUBE:
   case TGSI_TEXTURE_SHADOW2D:
   case TGSI_TEXTURE_SHADOWCUBE:
   case TGSI_TEXTURE_SHADOW2D_ARRAY:
      if (inst->Instruction.Opcode != TGSI_OPCODE_TXF)
         break;
      return false;
   default:
      return false;
   }
   if (!inst->Texture.NumOffsets)
      return true;
   const struct tgsi_texture_offset *offset = &inst->TexOffsets[0];
   return inst->Texture.NumOffsets == 1 && offset->File == TGSI_FILE_IMMEDIATE && offset->Index >= 0 &&
          (unsigned)offset->Index < r->immediates;
}

static bool
instruction_ok(struct reading *r, const struct tgsi_full_instruction *inst)
{
   enum kind kind = kind_of(inst->Instruction.Opcode);
   if (kind == UNKNOWN || (kind == FRAGMENTS && r->stage != MESA_SHADER_FRAGMENT) || !flow_ok(r, inst))
      return false;
   unsigned sources = inst->Instruction.NumSrcRegs;
   if (kind == LOOKUP && (!sources || !lookup_ok(r, inst, &inst->Src[--sources])))
      return false;
   for (unsigned i = 0; i < sources; i++) {
      if (!source_ok(r, &inst->Src[i]))
         return false;
   }
   for (unsigned i = 0; i < inst->Instruction.NumDstRegs; i++) {
      if (!destination_ok(r, &inst->Dst[i]))
         return false;
   }
   r->instructions++;
   return true;
}

/* ---- What it captures --------------------------------------------------- */

/* Whether what a shader captures (transform feedback) is what it writes,
 * into each buffer one component after the other: iris puts padding where
 * one is left out, in a list with room for the outputs alone. */
static bool
captured_ok(const struct reading *r, const struct pipe_stream_output_info *so)
{
   if (!so->num_outputs)
      return true;
   if (r->stage != MESA_SHADER_VERTEX)
      return false;
   unsigned end[PIPE_MAX_SO_BUFFERS] = {0};
   for (unsigned i = 0; i < so->num_outputs; i++) {
      const struct pipe_stream_output *o = &so->output[i];
      if (!r->has[TGSI_FILE_OUTPUT][o->register_index] || o->dst_offset != end[o->output_buffer] || o->stream)
         return false;
      /* The point's size is one number. */
      if ((int)o->register_index == r->point_size && (o->start_component || o->num_components != 1))
         return false;
      end[o->output_buffer] += o->num_components;
   }
   for (unsigned i = 0; i < PIPE_MAX_SO_BUFFERS; i++) {
      if (end[i] > MAX_CAPTURED || so->stride[i] != end[i])
         return false;
   }
   return true;
}

/* ---- The whole ---------------------------------------------------------- */

bool
vr_shader_ok(const struct vr_device *dev, const struct tgsi_token *tokens, struct vr_shader *s)
{
   struct reading r;
   memset(&r, 0, sizeof(r));
   r.dev = dev;
   r.stage = s->stage;
   r.point_size = -1;
   struct tgsi_parse_context p;
   if (tgsi_parse_init(&p, tokens) != TGSI_PARSE_OK)
      return false;
   bool ok = true;
   while (ok && !tgsi_parse_end_of_tokens(&p)) {
      tgsi_parse_token(&p);
      unsigned type = p.FullToken.Token.Type;
      /* Everything is declared before the code: the translation to NIR reads
       * a register where its declaration, met by then, put it. */
      if (type != TGSI_TOKEN_TYPE_INSTRUCTION && r.instructions)
         ok = false;
      else if (type == TGSI_TOKEN_TYPE_DECLARATION)
         ok = declaration_ok(&r, &p.FullToken.FullDeclaration);
      else if (type == TGSI_TOKEN_TYPE_IMMEDIATE)
         ok = ++r.immediates <= MAX_REGISTERS;
      else if (type == TGSI_TOKEN_TYPE_PROPERTY)
         ok = property_ok(&r, &p.FullToken.FullProperty);
      else
         ok = type == TGSI_TOKEN_TYPE_INSTRUCTION && instruction_ok(&r, &p.FullToken.FullInstruction);
   }
   tgsi_parse_free(&p);
   if (!ok || !r.ended || !captured_ok(&r, &s->so))
      return false;
   s->inputs = 0;
   for (unsigned i = 0; i < FEW && s->stage == MESA_SHADER_VERTEX; i++) {
      if (r.has[TGSI_FILE_INPUT][i])
         s->inputs = i + 1;
   }
   memcpy(s->constants, r.constants, sizeof(s->constants));
   s->varyings = r.varyings;
   return true;
}
