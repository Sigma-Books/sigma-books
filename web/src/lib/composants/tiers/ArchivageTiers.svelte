<!--
	Archivage et désarchivage d'un tiers. Jamais de suppression (consensus des moteurs, ADR 0031
	point 5) ; l'archivage est libre mais exige un motif. Le motif est un texte libre, conservé sur la
	fiche et effacé par l'anonymisation ; il n'entre pas dans le journal d'audit. Le serveur décide :
	son refus est affiché.
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import { archiverTiers, desarchiverTiers, type FicheTiers } from '#lib/api/tiers.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import { tick } from 'svelte';
	import { dateHeure } from '#lib/instants.ts';
	import type { Regional } from '#lib/regional.ts';
	import { BORNES, diagnostiquerMotif, messageProbleme, messageTiers } from '#lib/tiers.ts';
	import { traduire } from '#lib/i18n/index.ts';
	import '#lib/styles/editions.css';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		fiche: FicheTiers;
		regional: Regional;
		peutModifier: boolean;
		onmaj: (fiche: FicheTiers) => void;
	}

	let { cabinet, dossier, fiche, regional, peutModifier, onmaj }: Props = $props();

	let motif = $state('');
	let tente = $state(false);
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let fait = $state<'archive' | 'desarchive' | null>(null);
	let zone = $state<HTMLElement>();

	const probleme = $derived(tente ? diagnostiquerMotif(motif) : null);

	async function agir(archiver: boolean, evenement?: SubmitEvent): Promise<void> {
		evenement?.preventDefault();
		if (enCours || !peutModifier) return;
		erreur = null;
		fait = null;
		if (archiver) {
			tente = true;
			if (diagnostiquerMotif(motif) !== null) return;
		}
		enCours = true;
		try {
			const rendue = archiver
				? await archiverTiers(api, cabinet, dossier, fiche.id, motif.trim())
				: await desarchiverTiers(api, cabinet, dossier, fiche.id);
			fait = archiver ? 'archive' : 'desarchive';
			motif = '';
			tente = false;
			onmaj(rendue);
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
		await tick();
		zone?.focus();
	}
</script>

<section aria-labelledby="titre-archivage">
	<h2 id="titre-archivage">Archivage</h2>
	<p class="aide">{traduire('tiers.archivage.explication')}</p>

	<div bind:this={zone} tabindex="-1" aria-live="polite">
		{#if erreur}
			<div class="message message-erreur" role="alert">
				<p>Le changement n’a pas été fait. {messageTiers(erreur, 'archivage')}</p>
			</div>
		{/if}
		{#if fait}
			<div class="message message-succes" role="status">
				<p>{fait === 'archive' ? 'Tiers archivé.' : 'Tiers désarchivé.'}</p>
			</div>
		{/if}
	</div>

	{#if fiche.actif}
		<p>Ce tiers est <span class="badge">Actif</span>.</p>
		{#if peutModifier}
			<form onsubmit={(e) => agir(true, e)} novalidate>
				<div class="champ">
					<label for="archivage-motif">Motif de l’archivage</label>
					<input
						id="archivage-motif"
						type="text"
						autocomplete="off"
						required
						maxlength={BORNES.motif}
						aria-describedby={probleme ? 'archivage-erreur' : 'archivage-aide'}
						aria-invalid={probleme !== null}
						bind:value={motif}
					/>
					<span id="archivage-aide" class="aide">
						Texte libre, conservé sur la fiche ; il n’entre pas dans le journal d’audit.
					</span>
					{#if probleme}
						<span id="archivage-erreur" class="erreur-champ" role="alert">
							{messageProbleme(probleme)}
						</span>
					{/if}
				</div>
				<button type="submit" class="bouton bouton-secondaire" disabled={enCours}>
					Archiver ce tiers
				</button>
			</form>
		{/if}
	{:else}
		<p>
			Ce tiers est <span class="badge">Archivé</span>{#if fiche.archive_le}
				depuis le {dateHeure(fiche.archive_le, regional)}{/if}.
		</p>
		{#if fiche.motif_archivage}
			<p>Motif : <bdi>{fiche.motif_archivage}</bdi></p>
		{/if}
		{#if peutModifier}
			<button
				type="button"
				class="bouton bouton-secondaire"
				disabled={enCours}
				onclick={() => agir(false)}
			>
				Désarchiver ce tiers
			</button>
		{/if}
	{/if}
</section>

<style>
	.erreur-champ {
		color: var(--couleur-erreur);
		font-size: var(--taille-petite);
	}
</style>
