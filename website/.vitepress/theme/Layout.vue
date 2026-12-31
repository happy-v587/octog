<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

<script setup>
import DefaultTheme, { VPImage } from 'vitepress/theme'
import chinese from '../../zh/labels.json'
import { useData, withBase } from 'vitepress'

const { frontmatter, lang, theme } = useData()
</script>

<template>
  <DefaultTheme.Layout>
    <template #home-hero-image>
      <a class="hero-logo" href="https://github.com/octog" aria-label="octog on GitHub">
        <VPImage :image="theme.logo" />
      </a>
    </template>
    <template #doc-before>
      <div v-if="frontmatter.date" class="byline">
        <a :href="withBase(lang === 'zh-CN' ? '/zh/blog/' : '/blog/')">
          ← {{ lang === 'zh-CN' ? chinese.Blog : 'Blog' }}
        </a>
        <time :datetime="frontmatter.date">{{ frontmatter.date }}</time>
      </div>
    </template>
  </DefaultTheme.Layout>
</template>

<style scoped>
.hero-logo {
  display: block;
  width: min(100%, 500px);
  aspect-ratio: 8 / 3;
}

.byline {
  display: flex;
  justify-content: space-between;
  margin-bottom: 20px;
  color: var(--vp-c-text-2);
  font-size: 14px;
}

.byline a:hover { text-decoration: underline; }
</style>
