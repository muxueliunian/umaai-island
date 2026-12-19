/// 按插入顺序保存至多 N 项，长度不超过 u8::MAX。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Bounded<T, const N: usize> {
    values: [T; N],
    len: u8,
}

impl<T: Copy + Default, const N: usize> Default for Bounded<T, N> {
    fn default() -> Self {
        Self::empty_with([T::default(); N])
    }
}

impl<T, const N: usize> Bounded<T, N> {
    /// 用已初始化的存储创建空列表，初始值不参与枚举。
    pub(super) fn empty_with(values: [T; N]) -> Self {
        Self { values, len: 0 }
    }

    /// 容量或长度达到上限时返回 None，保留原有内容。
    pub(super) fn try_push(&mut self, value: T) -> Option<()> {
        let next = self.len.checked_add(1)?;
        *self.values.get_mut(usize::from(self.len))? = value;
        self.len = next;
        Some(())
    }

    /// 只返回已写入的元素。
    pub(super) fn as_slice(&self) -> &[T] {
        &self.values[..usize::from(self.len)]
    }
}
