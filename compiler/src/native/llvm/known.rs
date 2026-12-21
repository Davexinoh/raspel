//! A branch is an observation before slot zero. Only the baseline of
//! each individual scope can justify it, even for an all-absent tuple.
use super::KnownGuard;
use std::fmt::Write;

impl KnownGuard {
    // Called only after shape, Boolean and assumption validation.
    pub(super) fn split(&self, ir: &mut String, words: usize) {
        writeln!(
            ir,
            "  %known = icmp eq i64 %r{}, 1
  br i1 %known, label %visible, label %absent
absent:
  call void @llvm.memset.p0.i64(ptr %outputs, i8 0, i64 {}, i1 false)
  ret i32 0
visible:",
            self.root(),
            words * 8
        )
        .unwrap();
    }

    // The ABI permits overlapping buffers. With public buffer geometry,
    // snapshot only on overlap, before the first write. Otherwise consume
    // each pair immediately, avoiding a whole record of live registers.
    pub(super) fn stream(&self, ir: &mut String, first: usize, n: usize) {
        let words = n * 2;
        let bytes = n * 8;
        writeln!(
            ir,
            "  %input_end = getelementptr i64, ptr %p{first}, i64 {n}
  %output_end = getelementptr i64, ptr %outputs, i64 {words}
  %left = icmp ule ptr %input_end, %outputs
  %right = icmp ule ptr %output_end, %p{first}
  %disjoint = or i1 %left, %right
  br i1 %disjoint, label %stream, label %save
save:
  %saved = alloca [{n} x i64], align 16
  call void @llvm.memcpy.p0.p0.i64(ptr %saved, ptr %p{first}, i64 {bytes}, i1 false)
  br label %stream
stream:
  %src = phi ptr [ %p{first}, %visible ], [ %saved, %save ]"
        )
        .unwrap();
        for i in (0..n).step_by(2) {
            let offset = i * 2;
            writeln!(
                ir,
                "  %src{i} = getelementptr i64, ptr %src, i64 {i}
  %dst{i} = getelementptr i64, ptr %outputs, i64 {offset}"
            )
            .unwrap();
            if i + 1 == n {
                writeln!(
                    ir,
                    "  %last = load i64, ptr %src{i}, align 1
  %tail = insertelement <2 x i64> <i64 1, i64 0>, i64 %last, i32 1
  store <2 x i64> %tail, ptr %dst{i}, align 1"
                )
                .unwrap();
            } else {
                writeln!(ir, "  %pair{i} = load <2 x i64>, ptr %src{i}, align 1
  %packed{i} = shufflevector <2 x i64> <i64 1, i64 1>, <2 x i64> %pair{i}, <4 x i32> <i32 0, i32 2, i32 1, i32 3>
  store <4 x i64> %packed{i}, ptr %dst{i}, align 1").unwrap();
            }
        }
    }
}
