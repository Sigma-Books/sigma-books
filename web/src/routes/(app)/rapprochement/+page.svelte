<script lang="ts">
	import { invalidateAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import AdresseInvalide from '#lib/composants/AdresseInvalide.svelte';
	import MessageErreur from '#lib/composants/MessageErreur.svelte';
	import NavigationDossier from '#lib/composants/NavigationDossier.svelte';
	import EtatRapprochement from '#lib/composants/rapprochement/EtatRapprochement.svelte';
	import EtatsFiges from '#lib/composants/rapprochement/EtatsFiges.svelte';
	import ListePointages from '#lib/composants/rapprochement/ListePointages.svelte';
	import PointageManuel from '#lib/composants/rapprochement/PointageManuel.svelte';
	import { ROLES_SAISIE, ROLES_TRESORERIE_PARAMETRAGE } from '#lib/contexte-dossier.ts';
	import '#lib/styles/editions.css';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	const relire = () => invalidateAll();
</script>

<svelte:head>
	<title>Rapprochement — Sigma Books</title>
</svelte:head>

{#if data.contenu === null}
	<AdresseInvalide />
{:else if !data.contenu.ok}
	<h1>Rapprochement</h1>
	<MessageErreur erreur={data.contenu.erreur} contexte="Le rapprochement n’a pas pu être chargé." />
{:else}
	{@const { contexte, valeur } = data.contenu.valeur}
	<h1>Rapprochement — {contexte.nomDossier.nom}</h1>
	<NavigationDossier
		cabinet={contexte.cabinet}
		dossier={contexte.dossier}
		actif="rapprochement"
		role={contexte.membre.role}
	/>

	<section aria-labelledby="titre-compte-rapprochement">
		<h2 id="titre-compte-rapprochement">Compte de trésorerie</h2>
		{#if valeur.comptes.length === 0}
			<p>Aucun compte de trésorerie dans ce dossier.</p>
		{:else}
			<ul class="liste">
				{#each valeur.comptes as c (c.id)}
					<li>
						<a
							class="liste-lien"
							href={resolve(
								`rapprochement/?cabinet=${contexte.cabinet}&dossier=${contexte.dossier}&compte=${c.id}`
							)}
							aria-current={c.id === valeur.choisi ? 'page' : undefined}
						>
							<bdi>{c.nom}</bdi> — <span class="mono">{c.compte.numero}</span>{c.archive
								? ' (archivé)'
								: ''}
						</a>
					</li>
				{/each}
			</ul>
		{/if}
		{#if valeur.choisi !== null && valeur.compte === null}
			<div class="message message-erreur" role="alert">
				<p>Ce compte de trésorerie est introuvable dans ce dossier.</p>
			</div>
		{/if}
	</section>

	{#if valeur.compte !== null && valeur.detail !== null}
		{#if !valeur.detail.ok}
			<MessageErreur
				erreur={valeur.detail.erreur}
				contexte="Le rapprochement de ce compte n’a pas pu être lu."
			/>
		{:else}
			{@const d = valeur.detail.valeur}
			{@const peutPointer = ROLES_SAISIE.includes(contexte.membre.role)}
			<!-- Un déroulement par compte, relu après chaque changement : les résiduels viennent du serveur. -->
			{#key `${contexte.dossier}/${valeur.compte.id}`}
				<PointageManuel
					cabinet={contexte.cabinet}
					dossier={contexte.dossier}
					compte={valeur.compte.id}
					suggestions={d.suggestions}
					comptables={d.comptables}
					regional={contexte.regional}
					{peutPointer}
					onmaj={relire}
				/>
				<ListePointages
					cabinet={contexte.cabinet}
					dossier={contexte.dossier}
					compte={valeur.compte.id}
					pointages={d.pointages.pointages}
					suivant={d.pointages.suivant}
					regional={contexte.regional}
					{peutPointer}
					onmaj={relire}
				/>
				<EtatRapprochement
					cabinet={contexte.cabinet}
					dossier={contexte.dossier}
					compte={valeur.compte.id}
					regional={contexte.regional}
					peutFiger={ROLES_TRESORERIE_PARAMETRAGE.includes(contexte.membre.role)}
					onmaj={relire}
				/>
			{/key}
			<EtatsFiges
				cabinet={contexte.cabinet}
				dossier={contexte.dossier}
				compte={valeur.compte.id}
				etats={d.etats.etats}
				suivant={d.etats.suivant}
				regional={contexte.regional}
			/>
		{/if}
	{/if}
{/if}
